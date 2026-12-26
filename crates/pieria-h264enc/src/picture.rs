//! A picture while it is coded and predicted from.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::bits::{START_CODE, ZERO_WORD, least_bytes, nal, zero_words};
use crate::cabac::Coder;
use crate::chain::{Chain, lock};
use crate::deblock;
use crate::edge::{Line, Measure};
use crate::look::Look;
use crate::mb::Mb;
use crate::params::{Header, Role, Shape};
use crate::plane::{LIFT, LIFT_C, PAD, Source, Strip};
use crate::propagate::Worth;
use crate::row::Row;

/// Memory of pictures no longer needed, for the next ones.
#[derive(Debug, Default)]
pub(crate) struct Pool {
    pub(crate) strips: Mutex<Vec<Strip>>,
    pub(crate) sources: Mutex<Vec<Source>>,
}

impl Pool {
    /// A strip for `columns` macroblocks, which may hold another's samples.
    pub(crate) fn strip(&self, columns: usize) -> Strip {
        let kept = lock(&self.strips).pop();
        kept.unwrap_or_else(|| Strip::new(columns))
    }

    /// A source holding copies of the planes `y` and `c`, `width` bytes a line.
    pub(crate) fn source(&self, y: &[u8], c: &[u8], width: usize) -> Source {
        let mut source = lock(&self.sources).pop().unwrap_or_default();
        for (into, from) in [(&mut source.y, y), (&mut source.c, c)] {
            into.clear();
            into.extend_from_slice(from);
        }
        source.width = width;
        source
    }
}

/// About the most bytes a picture of `shape` takes, in work with all its rows' levels, or done and
/// kept to predict from.
pub(crate) fn memory(shape: &Shape, work: bool) -> u64 {
    let (columns, rows) = (shape.columns() as u64, shape.rows() as u64);
    let strip = |width: u64, lines: usize| width * lines as u64;
    let pad = PAD as u64;
    let strips =
        strip(16 * columns + 2 * pad, 16 + LIFT) + strip(16 * columns + 2 * pad, 8 + LIFT_C);
    let blocks = columns * rows;
    // The source, the bottoms of its macroblocks and, in work, their syntax.
    let lines = Line::MEMORY as u64;
    let syntax = if work {
        size_of::<Mb>() as u64 + 2 * 384
    } else {
        0
    };
    let worth = Worth::MEMORY as u64;
    crate::plan::memory(blocks) + rows * strips + blocks * (lines + 1 + worth + syntax)
}

/// A row's macroblocks and levels, for the entropy coder.
type Syntax = (Vec<Mb>, Vec<i16>);

/// A picture being coded, or being predicted from.
#[derive(Debug)]
pub(crate) struct Picture {
    pub(crate) header: Header,
    pub(crate) columns: usize,
    pub(crate) rows: usize,
    pub(crate) source: Source,
    /// Its first look, whose vectors searches start from, and how many pictures before it and
    /// after it the ones it is predicted from are.
    pub(crate) look: Arc<Look>,
    pub(crate) distance: [i16; 2],
    pub(crate) worth: Worth,
    /// The most bits it may take, and what the rate control's model says it takes, or 0.
    pub(crate) most: u64,
    pub(crate) expected: u64,
    /// What each row passes to the one below.
    pub(crate) lines: Vec<Line>,
    pub(crate) pool: Arc<Pool>,
    /// The rows reconstructed and deblocked, but for the last lines, which the next one's
    /// deblocking changes in its own strip.
    strips: Vec<OnceLock<Strip>>,
    /// Each row's macroblocks' [`Mb::still`], if B pictures may need them: there with its strip.
    still: Vec<OnceLock<Vec<u8>>>,
    /// How many of them are there, from the top.
    ready: AtomicUsize,
    /// Deblocking, which leaves each row's macroblocks to the next.
    filter: Chain<Row, Vec<Mb>>,
    /// Entropy coding.
    coder: Chain<Syntax, Option<Coder>>,
    /// Whether decoders' reconstruction is asked for.
    reconstruct: bool,
    /// What comes of it, and its size, which outlive the picture.
    pub(crate) output: Arc<Output>,
    pub(crate) size: Arc<OnceLock<Size>>,
}

/// What comes of a picture, once all is done. It outlives the picture, whose samples go back to
/// the [`Pool`] when nothing is predicted from them any more, however late this is taken.
#[derive(Debug, Default)]
pub(crate) struct Output(OnceLock<(Vec<u8>, Option<Vec<u8>>)>);

impl Output {
    /// Whether it is there.
    pub(crate) fn done(&self) -> bool {
        self.0.get().is_some()
    }

    /// The access unit and the reconstruction asked for, if they are there.
    pub(crate) fn take(self: Arc<Self>) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
        match Arc::try_unwrap(self) {
            Ok(Self(output)) => output.into_inner(),
            // The picture is still predicted from.
            Err(shared) => shared.0.get().cloned(),
        }
    }
}

/// The bits a picture took, and what they were estimated at while its rows were coded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Size {
    pub(crate) bits: u64,
    pub(crate) estimate: u64,
}

/// The pictures one is predicted from, by list: the one before it and the one after it.
pub(crate) type References = [Option<Arc<Picture>>; 2];

/// What a row's coming to the end of its work brought about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    /// More lines to predict from.
    Strip,
    /// The whole picture.
    Done,
}

impl Picture {
    pub(crate) fn new(
        shape: &Shape,
        header: Header,
        (source, look, worth): (Source, Arc<Look>, Worth),
        distance: [i16; 2],
        [most, expected]: [u64; 2],
        (pool, reconstruct): (Arc<Pool>, bool),
    ) -> Self {
        let (columns, rows) = (shape.columns(), shape.rows());
        let coder = Coder::new(header.slice(), columns, header.role, header.qp);
        Self {
            header,
            columns,
            rows,
            source,
            look,
            distance,
            worth,
            most,
            expected,
            lines: (0..rows).map(|_| Line::new(columns)).collect(),
            pool,
            strips: (0..rows).map(|_| OnceLock::new()).collect(),
            still: (0..rows).map(|_| OnceLock::new()).collect(),
            ready: AtomicUsize::new(0),
            filter: Chain::new(Vec::new()),
            coder: Chain::new(Some(coder)),
            reconstruct,
            output: Arc::default(),
            size: Arc::default(),
        }
    }

    /// Strip `row`, if it is there.
    pub(crate) fn strip(&self, row: usize) -> Option<&Strip> {
        self.strips.get(row)?.get()
    }

    /// Which blocks of row `row`'s macroblocks stand still, once its strip is there.
    pub(crate) fn still(&self, row: usize) -> Option<&[u8]> {
        self.still.get(row)?.get().map(Vec::as_slice)
    }

    /// How many strips are there, from the top.
    pub(crate) fn ready(&self) -> usize {
        self.ready.load(Ordering::Acquire)
    }

    /// Takes row `number`, coded, through deblocking and entropy coding, with any others that
    /// waited for it; `tell` hears of each event as it happens.
    pub(crate) fn finish(&self, shape: &Shape, number: usize, row: Row, tell: impl Fn(Event)) {
        self.filter.push(number, row, |number, mut row, above| {
            // A macroblock that codes no quantiser has the one before it (7.4.5).
            let mut qp = above.last().map_or(self.header.qp, |mb| mb.qp);
            for mb in &mut row.mbs {
                if mb.codes_qp() {
                    qp = mb.qp;
                }
                mb.qp = qp;
            }
            self.deblock(number, &mut row, above);
            above.clone_from(&row.mbs);
            if let Some(place) = self.still.get(number) {
                let _ = place.set(row.mbs.iter().map(Mb::still).collect());
            }
            if let Some(place) = self.strips.get(number) {
                // Each row comes once, so its place is empty.
                let _ = place.set(row.strip);
            }
            self.ready.store(number + 1, Ordering::Release);
            tell(Event::Strip);
            let syntax = (row.mbs, row.levels);
            self.coder
                .push(number, syntax, |number, (mbs, levels), coder| {
                    let last = number + 1 == self.rows;
                    if let Some(coder) = coder {
                        coder.row(&mbs, &levels, last);
                    }
                    if let Some(coder) = coder.take_if(|_| last) {
                        let mut unit = if self.header.role == Role::Key {
                            shape.parameter_sets()
                        } else {
                            Vec::new()
                        };
                        let (slice, bins) = coder.finish();
                        let start = unit.len();
                        nal(&mut unit, self.header.nal_byte(), &slice);
                        let bytes = unit.len() - start - START_CODE;
                        let zeros = zero_words(bins, bytes, self.rows * self.columns);
                        unit.extend(std::iter::repeat_n(ZERO_WORD, zeros).flatten());
                        let _ = self.size.set(Size {
                            bits: 8 * unit.len() as u64,
                            estimate: self.estimate(),
                        });
                        let whole = self.reconstruct.then(|| self.reconstruction(shape));
                        let _ = self.output.0.set((unit, whole));
                        tell(Event::Done);
                    }
                });
        });
    }

    /// The bits it is estimated to take, padding and all, once its rows are coded.
    fn estimate(&self) -> u64 {
        let last = self.lines.last();
        let all = |measure| {
            let [taken, _] = last.map_or([0; 2], |last| last.all(measure, self.columns));
            taken
        };
        let blocks = (self.rows * self.columns) as u64;
        all(Measure::Bits).max(8 * least_bytes(all(Measure::Bins), blocks))
    }

    /// Deblocks a row, the macroblocks above it being `above`.
    fn deblock(&self, number: usize, row: &mut Row, above: &[Mb]) {
        let before = number.checked_sub(1).and_then(|n| self.strip(n));
        if let Some(before) = before {
            // The strip above's last lines, not deblocked against this row yet.
            let tail = |from: &[u8], into: &mut [u8], len: usize| {
                let last = from.get(from.len() - len..);
                if let (Some(into), Some(last)) = (into.get_mut(..len), last) {
                    into.copy_from_slice(last);
                }
            };
            let stride = row.strip.stride;
            tail(&before.y, &mut row.strip.y, LIFT * stride);
            for (from, into) in before.c.iter().zip(&mut row.strip.c) {
                tail(from, into, LIFT_C * stride / 2);
            }
        }
        deblock::row(&mut row.strip, &row.mbs, before.map(|_| above));
        row.strip.finish();
    }

    /// The picture's reconstruction as NV12, cropped to `shape`, its last strip being there.
    fn reconstruction(&self, shape: &Shape) -> Vec<u8> {
        let (width, height) = (shape.width, shape.height);
        let mut out = Vec::with_capacity(width * height * 3 / 2);
        let line = |y: usize, side: usize, lift: usize| {
            let row = ((y + lift) / side).min(self.rows - 1);
            (self.strip(row), y + lift - row * side)
        };
        for y in 0..height {
            if let (Some(strip), at) = line(y, 16, LIFT) {
                let from = at * strip.stride + PAD;
                out.extend_from_slice(strip.y.get(from..from + width).unwrap_or_default());
            }
        }
        for y in 0..height / 2 {
            if let (Some(strip), at) = line(y, 8, LIFT_C) {
                let from = (at * strip.stride + PAD) / 2;
                let [u, v] = &strip.c;
                let of = |c: &[u8]| {
                    c.iter()
                        .skip(from)
                        .take(width / 2)
                        .copied()
                        .collect::<Vec<_>>()
                };
                out.extend(of(u).into_iter().zip(of(v)).flat_map(|(u, v)| [u, v]));
            }
        }
        out
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        let strips = self.strips.iter_mut().filter_map(OnceLock::take);
        lock(&self.pool.strips).extend(strips);
        lock(&self.pool.sources).push(std::mem::take(&mut self.source));
    }
}
