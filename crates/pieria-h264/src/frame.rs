//! A decoded picture as the pictures that predict from it read it: its samples and motion, a
//! macroblock row at a time, each row published once it won't change again, so a picture
//! decoding on another thread can predict from the rows above while the rest are decoded
//! (`docs/decisions/h264-cpu-decoder.md`).
//!
//! A row is final once the deblocking filter has passed the row below it, whose top edges
//! change its last lines. A picture is decoded into whole planes shared with the readers, who
//! see them from the top as far as they are finished ([`shared::Plane`],
//! `docs/decisions/h264-shared-planes.md`), so a reader reads them as it reads a picture held
//! whole; a row's motion is written once into a [`OnceLock`]. The count of rows published so far
//! is kept under a lock with a condition variable for readers to wait on. On one thread nothing
//! reads a picture before it is done, so its planes and motion are moved in whole instead, with
//! no copy. Buffers come back to a pool when the picture is dropped, so a stream doesn't
//! allocate a picture's worth of memory for every picture.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

use pieria_core::{Error, Limits};

use crate::picture::{Current, Motion, Planes};
use crate::sample::{Kept, Nine, Ten, Three};
use shared::Plane;

pub(crate) mod shared;

/// The motion of one macroblock row of a picture's blocks (four rows of 4x4 blocks, two of 8x8
/// blocks).
#[derive(Debug, Default)]
pub(crate) struct Row {
    mv: Vec<[[i16; 2]; 2]>,
    refs: Vec<[i8; 2]>,
    pics: Vec<[i32; 2]>,
    fields: Vec<bool>,
}

/// What a picture's rows keep of its motion for later pictures' direct prediction, which reads
/// only the co-located blocks of a reference picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    /// Every 4x4 block's vectors.
    All,
    /// The vectors of each macroblock's four corner blocks alone, all that direct prediction
    /// reads with `direct_8x8_inference_flag` set (8-189).
    Corners,
    /// None: a picture no other picture refers to.
    Nothing,
}

/// A whole picture's planes and motion.
pub(crate) type Whole = (Planes, Motion);

/// A picture's shared planes: Y, Cb and Cr.
pub(crate) type Shared<S> = [Plane<S>; 3];

/// Buffers of pictures no longer needed, to be written over by later pictures: rows, and
/// whole pictures.
#[derive(Debug, Default)]
pub(crate) struct Spare {
    /// The luma width and the bits per sample of the pictures the buffers are from: a picture
    /// of another size or depth empties the pool, so a stream that turns smaller doesn't keep
    /// the larger pictures' buffers.
    of: (usize, u32),
    rows: Vec<Row>,
    /// Buffers of shared planes, Y, Cb and Cr, by the samples they hold.
    pub(crate) planes: Vec<[Vec<u8>; 3]>,
    pub(crate) nine: Vec<[Vec<Nine>; 3]>,
    pub(crate) ten: Vec<[Vec<Ten>; 3]>,
    pub(crate) wholes: Vec<Whole>,
}

/// The spare buffers a decoder's pictures share.
pub(crate) type Pool = Arc<Mutex<Spare>>;

/// A picture's rows and how many are published.
#[derive(Debug)]
pub(crate) struct Frame {
    pub(crate) mbs_x: usize,
    pub(crate) mbs_y: usize,
    /// Bits per sample.
    pub(crate) bits: u32,
    rows: Vec<OnceLock<Row>>,
    /// Y, Cb and Cr read from the top as far as rows are published, once a worker decodes the
    /// picture: of the samples of the picture's depth; the others are never set.
    pub(crate) shared: OnceLock<Shared<u8>>,
    pub(crate) nine: OnceLock<Shared<Nine>>,
    pub(crate) ten: OnceLock<Shared<Ten>>,
    whole: OnceLock<Whole>,
    keep: Keep,
    /// Its place in decoding order, where the decoder gave it one.
    place: Option<u64>,
    /// Rows published, from the top: read without the lock when enough are.
    published: AtomicUsize,
    lock: Mutex<usize>,
    more: Condvar,
    pool: Option<Pool>,
}

impl Frame {
    /// A picture of 8 bits: [`Frame::of`].
    #[cfg(test)]
    pub(crate) fn new(
        mbs_x: usize,
        mbs_y: usize,
        limits: &Limits,
        pool: Option<Pool>,
    ) -> Result<Self, Error> {
        Self::of(8, (mbs_x, mbs_y), limits, pool)
    }

    /// A picture of `bits` bits per sample and `mbs_x` by `mbs_y` macroblocks with no row
    /// published, its buffers taken from `pool` where it has them and returned to it when
    /// dropped. Its planes are allocations within `limits`.
    pub(crate) fn of(
        bits: u32,
        (mbs_x, mbs_y): (usize, usize),
        limits: &Limits,
        pool: Option<Pool>,
    ) -> Result<Self, Error> {
        // What decoding the picture allocates is checked here, on the calling thread, so a
        // picture too large is refused at the same point however many threads decode.
        limits.allocation((mbs_x * mbs_y * 256) as u64 * sample_bytes(bits), 0)?;
        limits.elements((mbs_x * mbs_y * 16) as u64, 0)?;
        limits.allocation((mbs_x * mbs_y * 16 * 8) as u64, 0)?;
        if let Some(p) = &pool {
            let mut spare = p.lock().unwrap_or_else(PoisonError::into_inner);
            if spare.of != (mbs_x * 16, bits) {
                *spare = Spare {
                    of: (mbs_x * 16, bits),
                    ..Spare::default()
                };
            }
        }
        Ok(Self {
            mbs_x,
            mbs_y,
            bits,
            rows: (0..mbs_y).map(|_| OnceLock::new()).collect(),
            shared: OnceLock::new(),
            nine: OnceLock::new(),
            ten: OnceLock::new(),
            whole: OnceLock::new(),
            keep: Keep::All,
            place: None,
            published: AtomicUsize::new(0),
            lock: Mutex::new(0),
            more: Condvar::new(),
            pool,
        })
    }

    /// The frame, its rows keeping `keep` of its motion.
    pub(crate) fn keeping(mut self, keep: Keep) -> Self {
        self.keep = keep;
        self
    }

    /// The frame, at `place` of decoding order.
    pub(crate) fn placed(mut self, place: u64) -> Self {
        self.place = Some(place);
        self
    }

    /// Whether it is the picture at `place` of decoding order.
    pub(crate) fn is_at(&self, place: u64) -> bool {
        self.place == Some(place)
    }

    /// The luma width in samples.
    pub(crate) fn width(&self) -> usize {
        self.mbs_x * 16
    }

    /// The luma height in samples.
    pub(crate) fn height(&self) -> usize {
        self.mbs_y * 16
    }

    /// Copies the motion of rows `range` of `pic`, the picture this frame is for, out to be read,
    /// then says they are published; their samples are handed on already ([`Planes::hand_on`]).
    /// Rows already published are left as they are.
    pub(crate) fn publish(&self, pic: &Current, range: std::ops::Range<usize>) {
        let end = range.end.min(self.mbs_y);
        // Only this frame's own thread publishes, so the rows below the count are set.
        let start = range.start.max(self.published.load(Ordering::Acquire));
        for r in start..end {
            if let Some(cell) = self.rows.get(r)
                && cell.get().is_none()
            {
                let _ = cell.set(self.copy_motion(pic, r));
            }
        }
        self.say_published(end);
    }

    /// The picture's planes for its worker to decode into, in buffers from the pool where it has
    /// some; the frame keeps the other end of each, which reads the rows handed on.
    pub(crate) fn lend<S: Kept>(&self) -> Three<S> {
        let luma = self.width() * self.height();
        let spare = self.pool.as_ref().and_then(|p| {
            let mut spare = p.lock().unwrap_or_else(PoisonError::into_inner);
            S::spare(&mut spare).pop()
        });
        let [y, cb, cr] = spare.unwrap_or_default();
        // A new buffer comes zeroed from the system, which maps its pages only as rows are written
        // into them, so a picture holds memory as its rows are decoded; written by `resize`,
        // every page would be mapped at once.
        let fit = |buffer: Vec<S>, size: usize| {
            shared::split(if buffer.len() == size {
                buffer
            } else {
                vec![S::default(); size]
            })
        };
        let [(y, to_y), (cb, to_cb), (cr, to_cr)] =
            [fit(y, luma), fit(cb, luma / 4), fit(cr, luma / 4)];
        // A frame is decoded once: a second time would leave its readers the first planes.
        let _ = S::shared(self).set([y, cb, cr]);
        [to_y, to_cb, to_cr]
    }

    /// The motion of row `r` of `pic`, in buffers from the pool where it has some.
    fn copy_motion(&self, pic: &Current, r: usize) -> Row {
        let mut row = self
            .pool
            .as_ref()
            .and_then(|p| p.lock().unwrap_or_else(PoisonError::into_inner).rows.pop())
            .unwrap_or_default();
        let (w4, w8) = (self.mbs_x * 4, self.mbs_x * 2);
        let m = &pic.motion;
        row.mv.clear();
        row.refs.clear();
        row.pics.clear();
        row.fields.clear();
        if self.keep == Keep::Nothing {
            return row;
        }
        let mbs = m.fields.get(r * self.mbs_x..(r + 1) * self.mbs_x);
        row.fields.extend_from_slice(mbs.unwrap_or_default());
        let lines = m.mv.get(r * 4 * w4..(r + 1) * 4 * w4).unwrap_or_default();
        if self.keep == Keep::Corners {
            for line in lines.chunks(w4.max(1)).step_by(3) {
                row.mv
                    .extend(line.chunks(4).flat_map(|b| [b.first(), b.get(3)]).flatten());
            }
        } else {
            row.mv.extend_from_slice(lines);
        }
        row.refs
            .extend_from_slice(m.refs.get(r * 2 * w8..(r + 1) * 2 * w8).unwrap_or_default());
        row.pics
            .extend_from_slice(m.pics.get(r * 2 * w8..(r + 1) * 2 * w8).unwrap_or_default());
        row
    }

    /// Takes a whole decoded picture's planes and motion and says every row is published.
    pub(crate) fn publish_whole(&self, whole: Whole) {
        let _ = self.whole.set(whole);
        self.say_published(self.mbs_y);
    }

    /// Says the first `n` rows are published, waking the threads waiting for them.
    fn say_published(&self, n: usize) {
        let mut done = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if n > *done {
            *done = n;
            self.published.store(n, Ordering::Release);
            self.more.notify_all();
        }
    }

    /// Says every row is published, those never written read as empty: for a picture whose
    /// decoding stopped, so no thread waits for it forever.
    pub(crate) fn give_up(&self) {
        self.say_published(self.mbs_y);
    }

    /// Waits until the first `n` rows are published (all of them, for `n` past the picture).
    #[inline]
    pub(crate) fn wait(&self, n: usize) {
        let n = n.min(self.mbs_y);
        if self.published.load(Ordering::Acquire) < n {
            self.wait_long(n);
        }
    }

    /// [`Frame::wait`] for rows that weren't published when it looked.
    #[cold]
    fn wait_long(&self, n: usize) {
        let mut done = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        while *done < n {
            done = self.more.wait(done).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Whether a worker has taken the picture, which holds its samples from then on, or it is
    /// finished without one.
    pub(crate) fn begun(&self) -> bool {
        self.shared.get().is_some()
            || self.nine.get().is_some()
            || self.ten.get().is_some()
            || self.whole.get().is_some()
            || self.finished()
    }

    /// Whether the whole picture is published.
    pub(crate) fn finished(&self) -> bool {
        self.published.load(Ordering::Acquire) >= self.mbs_y
    }

    /// Waits until the whole picture is published.
    pub(crate) fn wait_all(&self) {
        self.wait(self.mbs_y);
    }

    /// The planes, Y, Cb and Cr, as far as they are published: whole if the picture was moved
    /// in whole, else the finished parts of the shared planes, the lines past them left out. A
    /// reader taking many lines takes them from these directly.
    pub(crate) fn whole_planes<S: Kept>(&self) -> Option<[&[S]; 3]> {
        if let Some((p, _)) = self.whole.get() {
            return Some(S::planes(p).map(|plane| &**plane));
        }
        S::shared(self)
            .get()
            .map(|planes| planes.each_ref().map(Plane::done))
    }

    /// Luma line `y`, whose row must be published; empty where it isn't, or where the picture's
    /// samples aren't `S`.
    pub(crate) fn luma<S: Kept>(&self, y: usize) -> &[S] {
        let w = self.width();
        let [plane, ..] = self.whole_planes().unwrap_or_default();
        plane.get(y * w..(y + 1) * w).unwrap_or_default()
    }

    /// Line `y` of chroma component `comp` (0 for Cb, 1 for Cr), as [`Frame::luma`].
    pub(crate) fn chroma<S: Kept>(&self, comp: usize, y: usize) -> &[S] {
        let w = self.width() / 2;
        let [_, cb, cr] = self.whole_planes().unwrap_or_default();
        let plane = if comp == 0 { cb } else { cr };
        plane.get(y * w..(y + 1) * w).unwrap_or_default()
    }

    /// The vectors of 4x4 block (`x`, `y`) of the picture's grid.
    /// What isn't kept reads as zero vectors, whether the picture came in rows or whole, so
    /// every thread count reads the same.
    pub(crate) fn mv(&self, x: usize, y: usize) -> [[i16; 2]; 2] {
        let w4 = self.mbs_x * 4;
        let corner = (y % 4).is_multiple_of(3) && (x % 4).is_multiple_of(3);
        if self.keep == Keep::Nothing || (self.keep == Keep::Corners && !corner) {
            return [[0; 2]; 2];
        }
        if let Some((_, motion)) = self.whole.get() {
            return motion.mv.get(y * w4 + x).copied().unwrap_or_default();
        }
        let at = match self.keep {
            Keep::All => (y % 4) * w4 + x,
            // Only corners are kept: the first and last block of each macroblock, in its first
            // and last line.
            _ => (y % 4 / 3) * (w4 / 2) + (x / 4) * 2 + x % 4 / 3,
        };
        self.rows
            .get(y / 4)
            .and_then(OnceLock::get)
            .and_then(|r| r.mv.get(at))
            .copied()
            .unwrap_or_default()
    }

    /// The reference indices and the vectors of the four corner blocks of macroblock (`x`, `y`)
    /// of the picture's grid, in the order of its 8x8 blocks, as [`Frame::refs`] and
    /// [`Frame::mv`] give each.
    pub(crate) fn corners(&self, x: usize, y: usize) -> [([i8; 2], [[i16; 2]; 2]); 4] {
        const NONE: ([i8; 2], [[i16; 2]; 2]) = ([-1; 2], [[0; 2]; 2]);
        let w4 = self.mbs_x * 4;
        // Where the macroblock's vectors and references start, and how far from there its
        // corners lie across and down.
        let (vectors, first, (right, down), refs, first8) =
            match (self.whole.get(), self.rows.get(y).and_then(OnceLock::get)) {
                _ if self.keep == Keep::Nothing => return [NONE; 4],
                (Some((_, m)), _) => {
                    let first = 4 * (y * w4 + x);
                    (&m.mv, first, (3, 3 * w4), &m.refs, y * w4 + 2 * x)
                }
                (None, Some(r)) if self.keep == Keep::Corners => {
                    (&r.mv, 2 * x, (1, w4 / 2), &r.refs, 2 * x)
                }
                (None, Some(r)) => (&r.mv, 4 * x, (3, 3 * w4), &r.refs, 2 * x),
                (None, None) => return [NONE; 4],
            };
        let pair = |row: usize| {
            let at = refs.get(first8 + row * (w4 / 2)..);
            let refs = at.and_then(<[_]>::first_chunk::<2>).copied();
            let mv = |at: usize| vectors.get(at).copied().unwrap_or_default();
            let at = first + row * down;
            (refs.unwrap_or([NONE.0; 2]), [mv(at), mv(at + right)])
        };
        let (([r0, r1], [m0, m1]), ([r2, r3], [m2, m3])) = (pair(0), pair(1));
        [(r0, m0), (r1, m1), (r2, m2), (r3, m3)]
    }

    /// Whether macroblock (`x`, `y`) of the picture's grid is a field macroblock of an MBAFF
    /// frame; false where nothing is kept.
    pub(crate) fn field_mb(&self, x: usize, y: usize) -> bool {
        if self.keep == Keep::Nothing {
            return false;
        }
        if let Some((_, motion)) = self.whole.get() {
            return motion
                .fields
                .get(y * self.mbs_x + x)
                .copied()
                .unwrap_or(false);
        }
        self.rows
            .get(y)
            .and_then(OnceLock::get)
            .and_then(|r| r.fields.get(x))
            .copied()
            .unwrap_or(false)
    }

    /// The reference indices and the pictures they name of 8x8 block (`x`, `y`) of the
    /// picture's 8x8 grid; −1 for none.
    pub(crate) fn refs(&self, x: usize, y: usize) -> ([i8; 2], [i32; 2]) {
        let w8 = self.mbs_x * 2;
        if self.keep == Keep::Nothing {
            return ([-1, -1], [-1, -1]);
        }
        if let Some((_, motion)) = self.whole.get() {
            let at = y * w8 + x;
            let refs = motion.refs.get(at).copied().unwrap_or([-1, -1]);
            let pics = motion.pics.get(at).copied().unwrap_or([-1, -1]);
            return (refs, pics);
        }
        let row = self.rows.get(y / 2).and_then(OnceLock::get);
        let at = (y % 2) * w8 + x;
        let refs = row.and_then(|r| r.refs.get(at)).copied();
        let pics = row.and_then(|r| r.pics.get(at)).copied();
        (refs.unwrap_or([-1, -1]), pics.unwrap_or([-1, -1]))
    }
}

/// The bytes a sample of `bits` bits is kept in.
pub(crate) fn sample_bytes(bits: u32) -> u64 {
    if bits > 8 { 2 } else { 1 }
}

/// The buffers of a picture's planes, if its worker has let go of them.
fn buffers<S>(planes: Shared<S>) -> Option<[Vec<S>; 3]> {
    let [y, cb, cr] = planes.map(Plane::into_vec);
    Some([y?, cb?, cr?])
}

impl Drop for Frame {
    fn drop(&mut self) {
        let Some(pool) = self.pool.take() else {
            return;
        };
        let mut spare = pool.lock().unwrap_or_else(PoisonError::into_inner);
        if spare.of != (self.width(), self.bits) {
            return;
        }
        spare
            .rows
            .extend(self.rows.iter_mut().filter_map(OnceLock::take));
        let Self {
            shared, nine, ten, ..
        } = self;
        spare.planes.extend(shared.take().and_then(buffers));
        spare.nine.extend(nine.take().and_then(buffers));
        spare.ten.extend(ten.take().and_then(buffers));
        spare.wholes.extend(self.whole.take());
    }
}

#[cfg(test)]
mod tests;
