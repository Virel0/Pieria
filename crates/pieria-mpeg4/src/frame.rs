//! Frames in memory: each decoded in place by one thread, a macroblock row at a time, while others
//! read the rows it has finished (`pieria_planes`).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

use pieria_core::{Error, Limits};
use pieria_planes::{Plane, Rest, split};

use crate::headers::Sequence;
use crate::parse::Mb;
use crate::predict::View;

/// Buffers of frames done with, for later ones of the same stream.
#[derive(Debug, Default)]
pub(crate) struct Spare {
    planes: Vec<[Vec<u8>; 3]>,
    pub(crate) mbs: Vec<Vec<Mb>>,
    /// The bytes of pictures.
    pub(crate) data: Vec<Vec<u8>>,
}

/// The buffers a stream's frames share.
pub(crate) type Pool = Arc<Mutex<Spare>>;

/// What `take` takes from `pool`.
pub(crate) fn spare<T>(pool: &Pool, take: impl FnOnce(&mut Spare) -> T) -> T {
    take(&mut pool.lock().unwrap_or_else(PoisonError::into_inner))
}

/// What couldn't be read of a frame's picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Lost {
    /// Macroblocks that couldn't be read.
    pub(crate) concealed: u32,
    /// Packets with damage.
    pub(crate) damaged: u32,
}

/// A frame as others read it: its three planes, whole macroblocks, lines one after another, there
/// from the top as far as they are finished, and its macroblocks once they are read.
#[derive(Debug)]
pub(crate) struct Frame {
    planes: [Plane; 3],
    /// Luma samples in a line; chroma has half.
    pub(crate) width: usize,
    pub(crate) height: usize,
    mbs: OnceLock<(Vec<Mb>, Lost)>,
    /// Macroblock rows finished, read without the lock when there are enough.
    rows: AtomicUsize,
    /// The most luma lines waited for.
    #[cfg(test)]
    waited: AtomicUsize,
    lock: Mutex<usize>,
    more: Condvar,
    failed: AtomicBool,
    pool: Pool,
}

/// The end of a frame's planes its samples are written to: the rows not finished yet.
pub(crate) type Unfinished = [Rest; 3];

impl Frame {
    /// A frame for `s` with nothing there yet, within `limits`, and where to write it.
    pub(crate) fn new(
        s: &Sequence,
        limits: &Limits,
        pool: &Pool,
    ) -> Result<(Self, Unfinished), Error> {
        let (width, height) = (s.coded_width() as usize, s.coded_height() as usize);
        let luma = width.saturating_mul(height);
        limits.allocation(luma as u64, 0)?;
        let [y, cb, cr] = spare(pool, |p| p.planes.pop()).unwrap_or_default();
        let fit = |buffer: Vec<u8>, size: usize| {
            split(if buffer.len() == size {
                buffer
            } else {
                vec![0; size]
            })
        };
        let ((y, to_y), (cb, to_cb)) = (fit(y, luma), fit(cb, luma / 4));
        let (cr, to_cr) = fit(cr, luma / 4);
        let frame = Self {
            planes: [y, cb, cr],
            width,
            height,
            mbs: OnceLock::new(),
            rows: AtomicUsize::new(0),
            #[cfg(test)]
            waited: AtomicUsize::new(0),
            lock: Mutex::new(0),
            more: Condvar::new(),
            failed: AtomicBool::new(false),
            pool: Arc::clone(pool),
        };
        Ok((frame, [to_y, to_cb, to_cr]))
    }

    /// Plane `i`, its lines there as far as [`Frame::wait`] has waited.
    pub(crate) fn view(&self, i: usize) -> View<'_> {
        let part = if i == 0 { 1 } else { 2 };
        let data = self.planes.get(i).map(Plane::done).unwrap_or_default();
        // The tests see no more than was waited for, whatever else is finished by luck.
        #[cfg(test)]
        let data = {
            let lines = self.waited.load(Ordering::Relaxed).min(self.height) / part;
            data.get(..lines * self.width / part).unwrap_or(data)
        };
        View {
            data,
            start: 0,
            stride: self.width / part,
            width: self.width / part,
            height: self.height / part,
            step: 1,
            first: 0,
        }
    }

    /// Makes `mbs` the frame's macroblocks.
    pub(crate) fn read(&self, mbs: Vec<Mb>, lost: Lost) {
        let _ = self.mbs.set((mbs, lost));
    }

    /// The frame's macroblocks, waiting for them to be read.
    pub(crate) fn mbs(&self) -> &[Mb] {
        &self.mbs.wait().0
    }

    /// What couldn't be read, waiting until everything was.
    pub(crate) fn lost(&self) -> Lost {
        self.mbs.wait().1
    }

    /// Hands on the next macroblock row of `rest`, this frame's, its samples final.
    pub(crate) fn hand_on(&self, rest: &mut Unfinished) {
        for (r, size) in rest.iter_mut().zip([16, 4, 4]) {
            r.hand_on(size * self.width);
        }
        self.publish(1);
    }

    fn publish(&self, rows: usize) {
        let mut done = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        *done = done.saturating_add(rows);
        self.rows.store(*done, Ordering::Release);
        self.more.notify_all();
    }

    /// Whether every row is finished.
    pub(crate) fn finished(&self) -> bool {
        self.rows.load(Ordering::Acquire) >= self.height / 16
    }

    /// Waits until the rows with the first `lines` luma lines are finished: all of them for more
    /// lines than there are.
    pub(crate) fn wait(&self, lines: usize) {
        #[cfg(test)]
        self.waited.fetch_max(lines, Ordering::Relaxed);
        let rows = lines.min(self.height).div_ceil(16);
        if self.rows.load(Ordering::Acquire) < rows {
            let done = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
            // A lock another thread panicked with still holds a count.
            let _done = self.more.wait_while(done, |done| *done < rows);
        }
    }

    /// Gives the frame up, so that no thread waits for it: its decoding stopped unexpectedly.
    pub(crate) fn fail(&self) {
        self.failed.store(true, Ordering::Release);
        self.read(Vec::new(), Lost::default());
        self.publish(self.height);
    }

    /// Whether the frame was given up.
    pub(crate) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        let mut pool = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let planes = std::mem::take(&mut self.planes).map(Plane::into_vec);
        if let [Some(y), Some(cb), Some(cr)] = planes {
            pool.planes.push([y, cb, cr]);
        }
        if let Some((mbs, _)) = self.mbs.take() {
            pool.mbs.push(mbs);
        }
    }
}

/// Where one macroblock row's samples go: each plane from the row's first line on.
#[derive(Debug)]
pub(crate) struct Out<'a> {
    pub(crate) planes: [&'a mut [u8]; 3],
    pub(crate) stride: [usize; 3],
}
