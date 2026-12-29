//! Frames in memory: each decoded in place by one thread, a row of macroblocks at a time, while
//! others read the rows it has finished (`pieria_planes`); and the segments of a frame's
//! macroblocks, which a later frame may take over.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use pieria_core::{Error, Limits};
use pieria_planes::{Plane, Rest, split};

/// How many lines of a plane above a row of macroblocks its loop filter reads or changes: what
/// stays with the thread decoding a frame when the rest of the row above is handed on.
pub(crate) const LEAD: usize = 4;

/// How far the work on a frame has come, in rows of macroblocks, for those waiting for them.
#[derive(Debug, Default)]
pub(crate) struct Progress {
    /// The same count as in `lock`, to read without it: most rows asked for are done already.
    seen: AtomicUsize,
    lock: Mutex<usize>,
    more: Condvar,
}

impl Progress {
    /// Says that the first `rows` rows are done.
    pub(crate) fn reach(&self, rows: usize) {
        let mut done = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        *done = (*done).max(rows);
        self.seen.store(*done, Ordering::Release);
        self.more.notify_all();
    }

    /// How many rows are done.
    #[inline]
    pub(crate) fn done(&self) -> usize {
        self.seen.load(Ordering::Acquire)
    }

    /// Waits until the first `rows` rows are done.
    #[inline]
    pub(crate) fn wait(&self, rows: usize) {
        if self.done() < rows {
            let done = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
            // A lock another thread panicked with still holds a count.
            let _done = self.more.wait_while(done, |done| *done < rows);
        }
    }
}

/// Which segment each macroblock is in.
#[derive(Debug)]
pub(crate) struct Segments {
    ids: Vec<AtomicU8>,
    pub(crate) progress: Progress,
}

impl Segments {
    /// Every one of `count` macroblocks in segment 0, `rows` rows of them done.
    pub(crate) fn new(count: usize, rows: usize) -> Self {
        let segments = Self {
            ids: (0..count).map(|_| AtomicU8::new(0)).collect(),
            progress: Progress::default(),
        };
        segments.progress.reach(rows);
        segments
    }

    /// The segment of macroblock `at`, whose row was waited for.
    #[inline]
    pub(crate) fn get(&self, at: usize) -> u8 {
        self.ids.get(at).map_or(0, |id| id.load(Ordering::Relaxed))
    }

    #[inline]
    pub(crate) fn set(&self, at: usize, id: u8) {
        if let Some(slot) = self.ids.get(at) {
            slot.store(id, Ordering::Relaxed);
        }
    }
}

/// Buffers of planes no frame holds any more, for the next frames' planes.
pub(crate) type Pool = Arc<Mutex<Vec<[Vec<u8>; 3]>>>;

/// The most frames' buffers a pool keeps.
const MOST_POOLED: usize = 12;

/// How large a frame is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Size {
    /// As it is shown, in pixels.
    pub(crate) shown: [usize; 2],
    /// In macroblocks.
    pub(crate) mbs: [usize; 2],
}

impl Size {
    pub(crate) fn new(width: u32, height: u32) -> Self {
        let shown = [width, height].map(|s| s as usize);
        Self {
            shown,
            mbs: shown.map(|s| s.div_ceil(16)),
        }
    }

    /// How many macroblocks there are.
    pub(crate) fn count(&self) -> usize {
        self.mbs[0] * self.mbs[1]
    }
}

/// A frame as others read it: its three planes of whole macroblocks, lines one after another, there
/// from the top as far as they are final.
#[derive(Debug)]
pub(crate) struct Frame {
    planes: [Plane; 3],
    pub(crate) size: Size,
    /// Whether it is its luma alone, the planes of chroma having no line.
    pub(crate) luma_only: bool,
    progress: Progress,
    /// The most lines of luma waited for.
    #[cfg(test)]
    waited: AtomicUsize,
    pool: Pool,
}

/// The end of a frame's planes its samples are written to: the rows not final yet.
pub(crate) type Unfinished = [Rest; 3];

/// A plane of a frame predicted from: lines of whole macroblocks.
#[derive(Debug, Clone, Copy)]
pub(crate) struct View<'a> {
    /// The lines that are final.
    pub(crate) data: &'a [u8],
    pub(crate) stride: usize,
    pub(crate) height: usize,
}

impl Frame {
    /// A frame of `size` with nothing there yet, within `limits`, and where to write it. Whatever an
    /// earlier frame left is in it: a frame writes every sample before handing it on.
    pub(crate) fn new(
        size: Size,
        luma_only: bool,
        limits: &Limits,
        pool: &Pool,
    ) -> Result<(Self, Unfinished), Error> {
        let luma = size.count() as u64 * 256;
        // The three planes together, as each comes from one frame's header.
        limits.allocation(luma + luma / 2, 0)?;
        let luma = luma as usize;
        let free = pool.lock().unwrap_or_else(PoisonError::into_inner).pop();
        let [y, u, v] = free.unwrap_or_default();
        let fit = |buffer: Vec<u8>, len: usize| {
            split(if buffer.len() == len {
                buffer
            } else {
                vec![0; len]
            })
        };
        let chroma = if luma_only { 0 } else { luma / 4 };
        let ((y, to_y), (u, to_u)) = (fit(y, luma), fit(u, chroma));
        let (v, to_v) = fit(v, chroma);
        let frame = Self {
            planes: [y, u, v],
            size,
            luma_only,
            progress: Progress::default(),
            #[cfg(test)]
            waited: AtomicUsize::new(0),
            pool: Arc::clone(pool),
        };
        Ok((frame, [to_y, to_u, to_v]))
    }

    /// Samples in a line of plane `i`.
    pub(crate) fn stride(&self, i: usize) -> usize {
        self.size.mbs[0] * if i == 0 { 16 } else { 8 }
    }

    /// Plane `i`, its lines there as far as [`Frame::wait`] has waited.
    #[inline]
    pub(crate) fn view(&self, i: usize) -> View<'_> {
        let data = self.planes.get(i).map(Plane::done).unwrap_or_default();
        let part = if i == 0 { 1 } else { 2 };
        // The tests see no more than was waited for, whatever else is done by luck.
        #[cfg(test)]
        let data = {
            let lines = self.waited.load(Ordering::Relaxed) / part;
            data.get(..lines.saturating_mul(self.stride(i)))
                .unwrap_or(data)
        };
        View {
            data,
            stride: self.stride(i),
            height: self.size.mbs[1] * 16 / part,
        }
    }

    /// Hands on what is final of `rest`, this frame's, once `rows` rows of macroblocks are
    /// reconstructed and filtered: all but the last [`LEAD`] lines of each plane, which the filter of
    /// the next row may read and change, or everything after the last row.
    pub(crate) fn hand_on(&self, rest: &mut Unfinished, rows: usize) {
        let last = rows >= self.size.mbs[1];
        for (i, plane) in rest.iter_mut().enumerate() {
            let (stride, lines) = (self.stride(i), if i == 0 { 16 } else { 8 });
            let total = self.size.mbs[1] * lines;
            let held = plane.len() / stride.max(1);
            let end = if last { total } else { rows * lines - LEAD };
            plane.hand_on((held + end).saturating_sub(total) * stride);
        }
        self.progress.reach(rows);
    }

    /// Waits until the first `lines` lines of luma, and half as many of chroma, are final: all of
    /// them for more lines than there are.
    #[inline]
    pub(crate) fn wait(&self, lines: usize) {
        #[cfg(test)]
        self.waited.fetch_max(lines, Ordering::Relaxed);
        // The lines held back are 4 in each plane, so 8 of luma are what covers those of chroma.
        let rows = lines.saturating_add(2 * LEAD).div_ceil(16);
        self.progress.wait(rows.min(self.size.mbs[1]));
    }

    /// Whether every row is final.
    pub(crate) fn finished(&self) -> bool {
        self.progress.done() >= self.size.mbs[1]
    }

    /// Hands on the rest of a frame whose decoding stopped, as zeros, so that no thread waits for
    /// it for ever; nothing is left of one that was decoded whole.
    pub(crate) fn finish(&self, rest: &mut Unfinished) {
        for plane in rest.iter_mut() {
            plane.fill(0);
            plane.hand_on(usize::MAX);
        }
        self.progress.reach(self.size.mbs[1]);
    }
}

impl Drop for Frame {
    /// Gives the planes' buffers back for the next frames'.
    fn drop(&mut self) {
        let planes = std::mem::take(&mut self.planes).map(Plane::into_vec);
        let mut pool = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
        if let [Some(y), Some(u), Some(v)] = planes
            && pool.len() < MOST_POOLED
        {
            pool.push([y, u, v]);
        }
    }
}

#[cfg(test)]
mod tests;
