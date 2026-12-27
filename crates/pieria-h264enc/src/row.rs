//! Coding one macroblock row of a picture: a task of [`crate::flow`].

use crate::analyse::{Analyst, Coded, From, NO_MODE, Near};
use crate::cost::THRIFT;
use crate::edge::{Bottom, Line, Measure};
use crate::even;
use crate::hold::{HOLD, Hold, SPARE, estimate, finer, held, saved};
use crate::intra::{Around, Edges};
use crate::mb::{BOTH, Kind, Mb, PAST, Vector};
use crate::motion::{DOWN, UP};
use crate::mvpred;
use crate::picture::{Picture, References};
use crate::plane::{Strip, Window};
use crate::tables::MAX_QP;

/// Luma lines a prediction may take above and below what its whole vector points at, and the
/// chroma's as much: three above for the 6-tap filter, four below for it and the search.
const MARGIN: isize = 4;

/// Rows of the reference picture below its own that a row waits for: enough that the lines its
/// vectors reach are final. Strip `r` holds them up to `16 r + 11`.
pub(crate) const BELOW: usize = 3;
const _: () = assert!(16 + DOWN as isize + MARGIN <= 16 * BELOW as isize + 12);

/// Macroblocks a row has done when the next one may start: a few, so that the two don't wait
/// for each other at every one.
pub(crate) const AHEAD: usize = 8;

/// A row coded, before deblocking.
#[derive(Debug)]
pub(crate) struct Row {
    pub(crate) strip: Strip,
    pub(crate) mbs: Vec<Mb>,
    pub(crate) levels: Vec<i16>,
}

/// A row being coded, between one macroblock and the next: what the next ones need of those before
/// them.
#[derive(Debug)]
pub(crate) struct Begun {
    out: Row,
    analyst: Analyst,
    hold: Hold,
    left: Option<Coded>,
    /// Above left of the next macroblock, and above it.
    above: [Option<Bottom>; 2],
    dense: bool,
    bits: [u32; 2],
    bins: [u32; 2],
}

/// Begins a row of `picture`, whose row above is [`AHEAD`] of it if there is one.
pub(crate) fn begin(picture: &Picture, above: Option<&Line>) -> Begun {
    let columns = picture.columns;
    Begun {
        out: Row {
            strip: picture.pool.strip(columns),
            mbs: Vec::with_capacity(columns),
            levels: Vec::with_capacity(columns * 64),
        },
        analyst: Analyst::new(picture.header.qp),
        hold: Hold::default(),
        left: None,
        above: [None, above.and_then(|above| above.get(0))],
        dense: false,
        bits: [0; 2],
        bins: [0; 2],
    }
}

/// Codes macroblock row `row` of `picture` from where `begun` is, predicting from `references`: none
/// for an intra picture, the one before for a P picture, and the one after too for a B picture.
/// Stops where the row above isn't far enough and says how many macroblocks of it to wait for, or
/// `None` at the end. Calls `ahead` when the next row can start or go on.
pub(crate) fn code(
    picture: &Picture,
    references: &References,
    row: usize,
    begun: &mut Begun,
    ahead: impl Fn(),
) -> Option<usize> {
    let columns = picture.columns;
    let top = 16 * row as isize;
    let reach = (
        top - UP as isize - MARGIN,
        top + 16 + DOWN as isize + MARGIN,
    );
    let [past, after] = references.each_ref().map(|reference| {
        let reference = reference.as_deref()?;
        Some(Window::new(reach, picture.rows, |r| reference.strip(r)))
    });
    let past_picture = references[0].as_deref();
    let vectors = picture.look.vectors(row);
    let source = picture.source.planes();
    let still = references[1].as_ref().and_then(|r| r.still(row));
    let own = picture.lines.get(row)?;
    let above = row.checked_sub(1).and_then(|r| picture.lines.get(r));
    let Begun {
        out,
        analyst,
        hold,
        left,
        above: [above_left, up],
        dense,
        bits,
        bins,
    } = begun;
    for column in out.mbs.len()..columns {
        let Ok(above_right) = bottom(above, column + 1) else {
            // A few more than the next one needs, so that it doesn't stop at every one.
            return Some((column + 2 + AHEAD).min(columns));
        };
        let mut near = near(left.as_ref(), [*above_left, *up, above_right]);
        let still = still.and_then(|s| s.get(column));
        near.still = still.copied().unwrap_or(0);
        near.seen = seen(vectors.get(column), picture.distance);
        let source = source.macroblock(column, row);
        let from = past.as_ref().map(|past| From {
            windows: [past, after.as_ref().unwrap_or(past)],
            lists: if after.is_some() { BOTH } else { PAST },
            x: 16 * column,
            y: 16 * row,
            width: 16 * columns,
        });
        *dense |= above_right.or(*up).is_some_and(|b| b.dense);
        if column.is_multiple_of(HOLD.min(columns.div_ceil(8))) {
            *hold = held(picture, past_picture, (row, column), *dense);
        }
        let (qp, usual) = (picture.header.qp, picture.look.detail);
        let worth = picture.worth.finer(row * columns + column);
        let mut wanted = even::steps(hold.steps, qp, even::detail(&source.y), usual, worth);
        if wanted != analyst.steps() {
            *analyst = Analyst::new(wanted);
        }
        let start = out.levels.len();
        let (coded, [some, some_bins]) = loop {
            let coded = analyst.code(&source, &near, from.as_ref(), &mut out.levels);
            let took = estimate(&coded.mb, out.levels.get(start..).unwrap_or_default());
            let raw = coded.mb.kind == Kind::IPcm && !hold.raw;
            let [some, _] = took;
            if !(raw || some > hold.each) || wanted == MAX_QP + THRIFT {
                break (coded, took);
            }
            out.levels.truncate(start);
            let coarser = (wanted + 6).min(MAX_QP + THRIFT);
            // The macroblocks after it are, too.
            hold.steps = (hold.steps + coarser - wanted).min(MAX_QP + THRIFT);
            wanted = coarser;
            *analyst = Analyst::new(wanted);
        };
        let [u, v] = &coded.samples.c;
        out.strip.put(column, &coded.samples.y, [u, v]);
        out.mbs.push(coded.mb);
        // What holding back adds, not what the macroblock's own detail does.
        let steps = hold.steps.saturating_sub(qp);
        let [saved, saved_bins] = saved(qp);
        for (sums, some, saved) in [
            (&mut *bits, some, saved),
            (&mut *bins, some_bins, saved_bins),
        ] {
            let at_own = (some * finer(steps, saved)) >> 8;
            for (sum, some) in sums.iter_mut().zip([some, at_own]) {
                *sum = u32::try_from(some).map_or(u32::MAX, |some| sum.saturating_add(some));
            }
        }
        *dense |= 3 * some_bins > 4 * (some + u64::from(SPARE));
        let all = [(Measure::Bits, *bits), (Measure::Bins, *bins)].map(|(measure, sums)| {
            let count = (column + 2).min(columns);
            let [taken, at_own] = above.map_or([0; 2], |above| above.all(measure, count));
            let [some, some_at_own] = sums.map(u64::from);
            [taken + some, at_own + some_at_own]
        });
        own.push(&lower(&coded, *bits, *dense), *bins, all);
        if column + 1 == AHEAD.min(columns) || own.awaited() {
            ahead();
        }
        (*left, *above_left, *up) = (Some(coded), *up, above_right);
    }
    None
}

impl Begun {
    /// The row, once [`code`] has come to its end.
    pub(crate) fn row(self) -> Row {
        self.out
    }
}

/// The vectors to the pictures `distance` before and after that a macroblock has if it goes on
/// moving as `vector` says it did from the picture before it, at half size.
fn seen(vector: Option<&Vector>, [before, after]: [i16; 2]) -> [Vector; 2] {
    let vector = vector.copied().unwrap_or_default();
    // Halves of a sample there are eight quarters here. A search holds them to its reach.
    [before, -after].map(|times| vector.map(|v| v.saturating_mul(8).saturating_mul(times)))
}

/// The row above isn't far enough.
struct Behind;

/// Looks at the row above before the row is left for another: some microseconds, about as long as
/// it takes over a macroblock.
const LOOKS: u32 = 50;

/// The bottom of macroblock `column` of the row above, if it is done or about to be; `None` where
/// there is no such macroblock.
fn bottom(above: Option<&Line>, column: usize) -> Result<Option<Bottom>, Behind> {
    let Some(above) = above.filter(|a| column < a.columns()) else {
        return Ok(None);
    };
    for _ in 0..LOOKS {
        if above.done() > column {
            return Ok(above.get(column));
        }
        std::hint::spin_loop();
    }
    Err(Behind)
}

/// What the row below needs of a macroblock.
fn lower(coded: &Coded, bits: [u32; 2], dense: bool) -> Bottom {
    let [.., y] = coded.samples.y;
    let [[.., u], [.., v]] = coded.samples.c;
    Bottom {
        y,
        c: [u, v],
        motion: coded.motion().map(|[_, _, a, b]| [a, b]),
        modes: coded.lower_modes,
        direct: coded.direct,
        bits,
        dense,
    }
}

/// What a macroblock is coded beside, from the one to its left and the ones above left, above
/// and above right, as far as they are there.
fn near(left: Option<&Coded>, [above_left, above, above_right]: [Option<Bottom>; 3]) -> Near {
    let edges = Edges {
        left: left.is_some(),
        top: above.is_some(),
        top_right: above_right.is_some(),
        top_left: above_left.is_some(),
    };
    let last = |line: &[u8]| line.last().copied().unwrap_or(0);
    let luma = Around {
        top: above.map_or([0; 16], |a| a.y),
        left: left.map_or([0; 16], |l| l.samples.y.map(|line| last(&line))),
        corner: above_left.map_or(0, |a| last(&a.y)),
        edges,
    };
    let chroma = |of: fn([[u8; 8]; 2]) -> [u8; 8], samples: Option<&[[u8; 8]; 8]>| Around {
        top: above.map_or([0; 8], |a| of(a.c)),
        left: samples.map_or([0; 8], |s| s.map(|line| last(&line))),
        corner: above_left.map_or(0, |a| last(&of(a.c))),
        edges,
    };
    let [u, v] = match left {
        Some(l) => l.samples.c.each_ref().map(Some),
        None => [None; 2],
    };
    let around = |list: usize| {
        let of = |b: Option<Bottom>| {
            let motion = b.and_then(|b| b.motion.get(list).copied());
            motion.unwrap_or_default()
        };
        let beside = left.and_then(|l| l.motion().get(list).copied());
        let ([_, b, _, d], [above_right, _]) = (beside.unwrap_or_default(), of(above_right));
        mvpred::Around {
            left: [b, d],
            above: of(above),
            above_right,
            above_left: of(above_left)[1],
        }
    };
    Near {
        luma,
        above_right: above_right.map_or([0; 8], |a| {
            a.y.first_chunk::<8>().copied().unwrap_or_default()
        }),
        chroma: [chroma(|[u, _]| u, u), chroma(|[_, v]| v, v)],
        motion: [around(0), around(1)],
        still: 0,
        seen: [[0; 2]; 2],
        direct: [left.and_then(|l| l.direct), above.and_then(|a| a.direct)],
        left_modes: left.map_or([NO_MODE; 4], |l| l.right_modes),
        above_modes: above.map_or([NO_MODE; 4], |a| a.modes),
    }
}
