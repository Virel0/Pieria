//! A picture being encoded: what its rows share, and what comes of it.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use pieria_videnc::chain::Chain;

use crate::cu::Mv;
use crate::finish::Finish;
use crate::inter::Reference;
use crate::mvpred::Lists;
use crate::params::{Header, Kind, Shape};
use crate::plane::{Plane, Source, Strip};
use crate::row::{Below, Row};
use crate::sample::Sample;
use crate::tone::Tone;

/// What a picture's threads share of one of its rows.
#[derive(Debug)]
pub(crate) struct Shared<T> {
    /// What the row left of each of its coding tree blocks.
    pub(crate) below: Vec<OnceLock<Below<T>>>,
    /// How many of them are done.
    pub(crate) done: AtomicUsize,
    /// Whether a thread is at work on the row, or the row is done.
    pub(crate) taken: AtomicBool,
    /// The row as the thread that last worked on it left it, if it isn't done.
    pub(crate) parked: Mutex<Option<Box<Row<T>>>>,
    /// The row's part of the stream.
    pub(crate) bytes: OnceLock<Vec<u8>>,
}

/// A picture.
#[derive(Debug)]
pub(crate) struct Picture<T> {
    /// What the stream's pictures share.
    pub(crate) shape: Arc<Shape>,
    /// Its header.
    pub(crate) header: Header,
    /// Its place among the pictures pushed.
    pub(crate) number: u64,
    /// The picture to encode.
    pub(crate) source: Source<T>,
    /// The pictures it is predicted from.
    pub(crate) lists: Lists,
    /// The most bits it may take, if it is held to any.
    pub(crate) most: u64,
    /// The bits the rate control takes it to take, if it is held to any.
    pub(crate) expected: u64,
    /// How many steps coarser than the picture each coding tree block of 64 is coded, line by
    /// line as the look ahead has them, if any is.
    pub(crate) steps: Vec<i8>,
    /// What fades to later pictures are found by.
    pub(crate) tone: Option<Tone>,
    /// In a fade, luma without it, which vectors are searched for by.
    pub(crate) sought: Option<Plane<T>>,
    /// The vectors into each list to start searching from, for each block of 16, if there are any.
    pub(crate) starts: [Vec<Mv>; 2],
    /// Whether each block of 16 may be coded from the samples around it, in a live stream.
    pub(crate) own: Vec<bool>,
    /// Whether, in a live stream, much of it is predicted from the one before so badly that bits
    /// go there whatever is tried.
    pub(crate) crowded: bool,
    /// How much coarser each block of 16 is coded, in 64ths of a step.
    pub(crate) fine: Vec<i16>,
    /// For each row of coding tree blocks, what the look ahead has its first ones cost
    /// together, from none to all of them: empty if the picture isn't held to any bits.
    pub(crate) costs: Vec<Vec<u64>>,
    /// Its rows of coding tree blocks.
    pub(crate) rows: Vec<Shared<T>>,
    /// Each row as decoders reconstruct it, once the filters are through with it.
    pub(crate) strips: Vec<OnceLock<Strip<T>>>,
    /// How many of those are there, from the first on.
    pub(crate) filtered: AtomicUsize,
    /// How many rows' parts of the stream aren't there yet.
    pub(crate) uncoded: AtomicUsize,
    /// The rows as they come to be finished: the row before waits.
    pub(crate) finish: Chain<Box<Row<T>>, Finish<T>>,
}

impl<T: Sample> Picture<T> {
    /// A picture of `shape` to code as `header` says.
    pub(crate) fn new(
        shape: &Arc<Shape>,
        header: Header,
        number: u64,
        source: Source<T>,
        lists: Lists,
    ) -> Self {
        let (columns, rows) = (shape.columns(), shape.rows());
        Self {
            shape: Arc::clone(shape),
            header,
            number,
            source,
            lists,
            most: u64::MAX,
            expected: 0,
            steps: Vec::new(),
            fine: Vec::new(),
            own: Vec::new(),
            crowded: false,
            starts: [Vec::new(), Vec::new()],
            tone: None,
            sought: None,
            costs: Vec::new(),
            rows: (0..rows)
                .map(|_| Shared {
                    below: (0..columns).map(|_| OnceLock::new()).collect(),
                    done: AtomicUsize::new(0),
                    taken: AtomicBool::new(false),
                    parked: Mutex::new(None),
                    bytes: OnceLock::new(),
                })
                .collect(),
            strips: (0..rows).map(|_| OnceLock::new()).collect(),
            filtered: AtomicUsize::new(0),
            uncoded: AtomicUsize::new(rows),
            finish: Chain::new(Finish::new()),
        }
    }

    /// The picture's quantiser as its blocks have theirs, with [`Shape::offset`].
    pub(crate) fn qp(&self) -> u8 {
        self.header.qp.saturating_add_unsigned(self.shape.offset()) as u8
    }

    /// Whether the picture has sample adaptive offsets: of a live stream's, no B picture does.
    pub(crate) fn offsets(&self) -> bool {
        self.header.offset() && !(self.shape.live && self.header.kind == Kind::B)
    }

    /// The picture as one to predict from.
    pub(crate) fn reference(&self) -> Reference<'_, T> {
        Reference {
            strips: &self.strips,
            ctu_log2: self.shape.ctu_log2,
            lines: self.shape.coded[1],
            lists: self.lists,
        }
    }

    /// The luma that vectors are searched for by.
    pub(crate) fn sought(&self) -> Option<&Plane<T>> {
        self.sought.as_ref().or(self.source.planes.first())
    }

    /// Whether every row's part of the stream is there.
    pub(crate) fn coded(&self) -> bool {
        self.uncoded.load(Ordering::Acquire) == 0
    }

    /// Whether every row is reconstructed and filtered.
    pub(crate) fn whole(&self) -> bool {
        self.filtered.load(Ordering::Acquire) == self.rows.len()
    }

    /// The bits its rows took, once it is [`Picture::coded`].
    pub(crate) fn bits(&self) -> u64 {
        let rows = self
            .rows
            .iter()
            .map(|row| row.bytes.get().map_or(0, Vec::len));
        8 * rows.sum::<usize>() as u64
    }

    /// The picture's NAL unit, once it is [`Picture::coded`].
    pub(crate) fn unit(&self, out: &mut Vec<u8>) {
        let rows: Vec<Vec<u8>> = self
            .rows
            .iter()
            .map(|row| row.bytes.get().cloned().unwrap_or_default())
            .collect();
        self.header.slice_with(&rows, self.offsets(), out);
    }

    /// The picture as decoders reconstruct it, as NV12 or P010 at the size shown, once it is
    /// [`Picture::whole`].
    pub(crate) fn reconstruction(&self) -> Vec<u8> {
        let [width, height] = self.shape.size;
        let depth = self.shape.depth;
        let mut out = Vec::with_capacity(width * height * 3 / 2 * T::BYTES);
        let reference = self.reference();
        for y in 0..height {
            let line = reference.line(0, y as isize);
            for &v in line.iter().skip(Strip::<T>::pad(0)).take(width) {
                v.write(depth, &mut out);
            }
        }
        for y in 0..height / 2 {
            let (cb, cr) = (reference.line(1, y as isize), reference.line(2, y as isize));
            let pad = Strip::<T>::pad(1);
            for (&b, &r) in cb.iter().zip(cr).skip(pad).take(width / 2) {
                b.write(depth, &mut out);
                r.write(depth, &mut out);
            }
        }
        out
    }
}
