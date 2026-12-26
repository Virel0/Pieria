//! A picture as others read it, for prediction and output ([`Picture`]): its samples and motion,
//! filled in from the top as the loop filters are done with its lines, so that pictures decoding
//! on other threads can predict from the lines above while the rest are decoded
//! (`docs/decisions/hevc-cpu-decoder.md`).
//!
//! A reader waits for the lines it needs ([`Picture::wait`]); on one thread they are always
//! there, as a picture is decoded whole before the next. A picture is shared by reference count
//! with the pictures that predict from it, and its buffers go back to a [`Pool`] when the last
//! of them lets it go, so a stream doesn't allocate a picture's worth of memory for every
//! picture.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

use pieria_core::{Error, Limits};

use crate::layout::Layout;
use crate::picture::{Motion, NO_SLICE, SliceInfo};
use crate::plane::{Part, Samples};
use crate::shared::{Filled, spare_for_line};

/// The buffers of a picture no longer needed.
#[derive(Debug)]
pub(crate) struct Spare {
    planes: [Samples; 3],
    motion: Vec<Motion>,
    ctb_slice: Vec<u32>,
}

/// The buffers of pictures no longer needed, for later pictures to take.
pub(crate) type Pool = Arc<Mutex<Vec<Spare>>>;

/// The planes Y, Cb and Cr, a line after another with no padding, filled in from the top.
#[derive(Debug)]
pub(crate) enum Planes {
    Bytes([Filled<u8>; 3]),
    Words([Filled<u16>; 3]),
}

/// A picture for others to read.
#[derive(Debug)]
pub(crate) struct Picture {
    pub(crate) planes: Planes,
    /// Its size in luma samples.
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) bit_depth: u32,
    pub(crate) poc: i32,
    /// The [`Motion`] of each 16x16 luma block's top-left 4x4 block, all a later picture reads
    /// of it (8.5.3.2.8), and for each coding tree block which of `slices` decoded it.
    pub(crate) motion: Filled<Motion>,
    pub(crate) ctb_slice: Filled<u32>,
    /// What each slice left, once they are known: before any line of the picture is read.
    pub(crate) slices: OnceLock<Vec<SliceInfo>>,
    ctb_log2: u32,
    ctbs_wide: usize,
    /// The luma lines from the top that are filled in, with chroma's beside them and the motion
    /// of every row of coding tree blocks they begin: read without the lock when there are
    /// enough.
    lines: AtomicUsize,
    lock: Mutex<usize>,
    more: Condvar,
    /// Where its buffers go once it isn't needed.
    pool: Option<Pool>,
}

/// One plane of a picture, as far as it is filled in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct View<'a> {
    pub(crate) samples: Part<'a>,
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl View<'_> {
    /// Where sample (`x`, `y`) lies among the plane's.
    #[inline(always)]
    pub(crate) fn at(&self, x: usize, y: usize) -> usize {
        y * self.width + x
    }
}

impl Picture {
    /// A picture of `layout`'s size at `bit_depth` with nothing filled in, within `limits`, its
    /// buffers from `pool` where it has them, to go back there when it is dropped.
    pub(crate) fn new(
        layout: &Layout,
        bit_depth: u32,
        poc: i32,
        limits: &Limits,
        pool: &Pool,
    ) -> Result<Self, Error> {
        let (w, h) = (layout.width, layout.height);
        let each = if bit_depth > 8 { 2 } else { 1 };
        let sizes = [w * h, (w / 2) * (h / 2), (w / 2) * (h / 2)];
        for size in sizes {
            limits.allocation(size as u64 * each, 0)?;
        }
        let blocks = w.div_ceil(16) * h.div_ceil(16);
        limits.elements(blocks as u64, 0)?;
        limits.allocation(blocks as u64 * size_of::<Motion>() as u64, 0)?;
        let spare = spare(pool, sizes, layout, bit_depth);
        let (planes, motion, ctb_slice) = match spare {
            Some(s) => (s.planes, s.motion, s.ctb_slice),
            None => (
                // Fresh from the system, whose pages come zeroed as they are first written.
                sizes.map(|n| {
                    // With room to start each plane at a cache line.
                    if bit_depth > 8 {
                        Samples::Words(vec![0; n + spare_for_line::<u16>()])
                    } else {
                        Samples::Bytes(vec![0; n + spare_for_line::<u8>()])
                    }
                }),
                vec![Motion::default(); blocks],
                vec![NO_SLICE; layout.ctbs()],
            ),
        };
        let planes = match planes {
            [Samples::Bytes(y), Samples::Bytes(cb), Samples::Bytes(cr)] => {
                Planes::Bytes([y, cb, cr].map(Filled::aligned))
            }
            [y, cb, cr] => Planes::Words([y, cb, cr].map(|s| Filled::aligned(s.into_words()))),
        };
        Ok(Self {
            planes,
            width: w,
            height: h,
            bit_depth,
            poc,
            motion: Filled::new(motion),
            ctb_slice: Filled::new(ctb_slice),
            slices: OnceLock::new(),
            ctb_log2: layout.ctb_log2,
            ctbs_wide: layout.ctbs_wide,
            lines: AtomicUsize::new(0),
            lock: Mutex::new(0),
            more: Condvar::new(),
            pool: Some(Arc::clone(pool)),
        })
    }

    /// A picture of `layout`'s size with every sample mid-grey and no motion, standing for a
    /// reference picture the stream doesn't hold (8.3.3.2).
    pub(crate) fn grey(
        layout: &Layout,
        bit_depth: u32,
        poc: i32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let mut grey = Self::new(layout, bit_depth, poc, limits, &Pool::default())?;
        grey.pool = None;
        let value = 1u16 << (bit_depth - 1);
        match &grey.planes {
            Planes::Bytes(p) => p
                .iter()
                .for_each(|p| p.fill(usize::MAX, |_, room| room.fill(value as u8))),
            Planes::Words(p) => p
                .iter()
                .for_each(|p| p.fill(usize::MAX, |_, room| room.fill(value))),
        }
        grey.publish(layout.height);
        Ok(grey)
    }

    /// Whether its planes are `width` by `height` luma samples at `bit_depth`.
    pub(crate) fn fits(&self, width: usize, height: usize, bit_depth: u32) -> bool {
        (self.width, self.height, self.bit_depth) == (width, height, bit_depth)
    }

    /// Whether it has `other`'s size and bit depth.
    pub(crate) fn is_like(&self, other: &Self) -> bool {
        self.fits(other.width, other.height, other.bit_depth)
    }

    /// Plane `c`, as far as it is filled in.
    #[inline]
    pub(crate) fn view(&self, c: usize) -> View<'_> {
        let samples = match &self.planes {
            Planes::Bytes(p) => Part::Bytes(p.get(c).map_or(&[], Filled::filled)),
            Planes::Words(p) => Part::Words(p.get(c).map_or(&[], Filled::filled)),
        };
        let sub = usize::from(c > 0);
        View {
            samples,
            width: self.width >> sub,
            height: self.height >> sub,
        }
    }

    /// The motion of the block covering luma sample (`x`, `y`) rounded down to a multiple of
    /// 16, with the reference lists of the slice that decoded it; None for an intra block or
    /// one no slice decoded. Waits for its row of coding tree blocks.
    pub(crate) fn collocated(&self, x: usize, y: usize) -> Option<(Motion, &SliceInfo)> {
        let row = y >> self.ctb_log2;
        self.wait((row << self.ctb_log2) + 1);
        let at = (y >> 4) * self.width.div_ceil(16) + (x >> 4);
        let m = *self.motion.filled().get(at)?;
        if !m.uses(0) && !m.uses(1) {
            return None;
        }
        let rs = row * self.ctbs_wide + (x >> self.ctb_log2);
        let i = *self.ctb_slice.filled().get(rs)?;
        Some((m, self.slices.get()?.get(i as usize)?))
    }

    /// Says the first `n` luma lines, and what goes with them, are filled in, waking the
    /// threads waiting for them.
    pub(crate) fn publish(&self, n: usize) {
        let mut done = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if n > *done {
            *done = n;
            self.lines.store(n, Ordering::Release);
            self.more.notify_all();
        }
    }

    /// Says every line is filled in, those never written left out of what a reader gets: for a
    /// picture whose decoding stopped, so no thread waits for it forever.
    pub(crate) fn give_up(&self) {
        self.publish(self.height);
    }

    /// Waits until the first `n` luma lines are filled in; all of them, for an `n` past the
    /// picture.
    #[inline]
    pub(crate) fn wait(&self, n: usize) {
        let n = n.min(self.height);
        if self.lines.load(Ordering::Acquire) < n {
            self.wait_long(n);
        }
    }

    #[cold]
    fn wait_long(&self, n: usize) {
        let mut done = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        while *done < n {
            done = self.more.wait(done).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Whether the whole picture is filled in.
    pub(crate) fn finished(&self) -> bool {
        self.lines.load(Ordering::Acquire) >= self.height
    }

    /// Waits until the whole picture is filled in.
    pub(crate) fn wait_all(&self) {
        self.wait(self.height);
    }
}

/// Buffers from `pool` for planes of `sizes` samples at `bit_depth` of a picture of `layout`;
/// those of other pictures it holds are dropped.
fn spare(pool: &Pool, sizes: [usize; 3], layout: &Layout, bit_depth: u32) -> Option<Spare> {
    let blocks = layout.width.div_ceil(16) * layout.height.div_ceil(16);
    let mut pool = pool.lock().unwrap_or_else(PoisonError::into_inner);
    while let Some(spare) = pool.pop() {
        let mut planes = spare.planes.iter().zip(sizes);
        let more = if bit_depth > 8 {
            spare_for_line::<u16>()
        } else {
            spare_for_line::<u8>()
        };
        if planes.all(|(p, n)| p.len() == n + more && p.suits(bit_depth))
            && spare.motion.len() == blocks
            && spare.ctb_slice.len() == layout.ctbs()
        {
            return Some(spare);
        }
    }
    None
}

impl Drop for Picture {
    fn drop(&mut self) {
        let Some(pool) = self.pool.take() else {
            return;
        };
        let empty = || Planes::Bytes([(); 3].map(|()| Filled::new(Vec::new())));
        let spare = Spare {
            planes: match std::mem::replace(&mut self.planes, empty()) {
                Planes::Bytes(p) => p.map(|p| Samples::Bytes(p.into_vec())),
                Planes::Words(p) => p.map(|p| Samples::Words(p.into_vec())),
            },
            motion: std::mem::replace(&mut self.motion, Filled::new(Vec::new())).into_vec(),
            ctb_slice: std::mem::replace(&mut self.ctb_slice, Filled::new(Vec::new())).into_vec(),
        };
        let mut pool = pool.lock().unwrap_or_else(PoisonError::into_inner);
        pool.push(spare);
    }
}

#[cfg(test)]
mod tests;
