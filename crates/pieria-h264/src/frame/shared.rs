//! A plane filled from the top by the thread decoding its picture while other threads read the
//! part filled so far (`docs/decisions/h264-shared-planes.md`): the one `unsafe` of the crate
//! outside its `simd` module.
//!
//! The samples, bytes or two bytes each, are plain numbers with no padding and nothing to drop.
//! Those below the filled count are written once, before the count is raised past them
//! with release ordering, and never again while the plane lives; a reader takes a slice of them
//! after an acquire load of the count. Filling reads the count and copies in past it under one
//! lock, so no two threads fill at once, a second filler can't put bytes at a place the first
//! has moved past, and no reader's slice reaches what is being written.

#![allow(unsafe_code)]

use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// A plane's samples, filled from the start.
#[derive(Debug)]
pub(crate) struct Plane<S = u8> {
    /// The start of the buffer, a `Box<[S]>` of `len` samples this plane owns.
    data: NonNull<S>,
    len: usize,
    /// How many samples from the start are filled, and final.
    filled: AtomicUsize,
    /// Held while filling, so only one thread fills at a time.
    filling: Mutex<()>,
}

// SAFETY: the buffer is owned by the plane and reached only through `filled` (samples that are no
// longer written) and `fill_from` (samples no reader can reach yet, under a lock), so sharing a
// plane between threads, or moving it to another, can't make two threads touch a sample at
// once with one of them writing. `S` itself may go to another thread, and be read from several.
unsafe impl<S: Send + Sync> Send for Plane<S> {}
// SAFETY: as for `Send`.
unsafe impl<S: Send + Sync> Sync for Plane<S> {}

impl<S: Copy> Plane<S> {
    /// A plane in `buffer`, nothing filled: what the buffer held is never read.
    pub(crate) fn new(buffer: Vec<S>) -> Self {
        let boxed = buffer.into_boxed_slice();
        let len = boxed.len();
        let data = NonNull::from(Box::leak(boxed)).cast::<S>();
        Self {
            data,
            len,
            filled: AtomicUsize::new(0),
            filling: Mutex::new(()),
        }
    }

    /// Fills the plane from `source`, a copy of the plane from its sample `from` on as far as it
    /// is decoded: the plane's samples from the end of the part filled up to `to` (and no further
    /// than the plane or `source` reach) are copied in from their place in `source` and counted
    /// as filled. The filled length is read and the samples copied under one lock, so each
    /// goes where it belongs whoever fills, and samples filled already are never written again.
    /// A source starting past the filled part, which would leave a gap, gives nothing. Gives how
    /// many samples it copied.
    #[cfg(test)]
    pub(crate) fn fill_from(&self, source: &[S], from: usize, to: usize) -> usize {
        self.fill_with(source, from, to, crate::simd::stream_twin)
    }

    /// [`Plane::fill_from`], the samples copied by `copy`: from its first slice over its second,
    /// which is as long. What it writes must be ordered before what this thread does after it,
    /// as all but the stores past the caches are and [`crate::simd::stream`] sees to.
    pub(crate) fn fill_with(
        &self,
        source: &[S],
        from: usize,
        to: usize,
        copy: impl FnOnce(&[S], &mut [S]),
    ) -> usize {
        let _only = self.filling.lock().unwrap_or_else(PoisonError::into_inner);
        // Only changed under the lock, which this thread holds.
        let at = self.filled.load(Ordering::Relaxed);
        debug_assert!(
            from <= at,
            "a source starting past the filled part: {from} > {at}"
        );
        let end = to.min(self.len).min(source.len().saturating_add(from));
        let (Some(start), Some(stop)) = (at.checked_sub(from), end.checked_sub(from)) else {
            return 0;
        };
        let Some(samples) = source.get(start..stop) else {
            return 0;
        };
        let n = samples.len();
        if n == 0 {
            return 0;
        }
        // SAFETY: `at + n <= len`, so the `n` samples from `at` lie inside the buffer, which the
        // plane owns and which held samples when it was given. No reader holds a slice reaching
        // them: `filled` hands out at most the samples before `filled`, which is `at` until the
        // store below, and so ends before `at`. No other thread writes them: writing takes the
        // lock. `samples` can't overlap them either: they lie in `source`, which, were it a slice
        // `filled` handed out, would end at or before `at`, where they start. So this slice is
        // the only one of them, and it is gone before the store below.
        let room = unsafe { std::slice::from_raw_parts_mut(self.data.as_ptr().add(at), n) };
        copy(samples, room);
        self.filled.store(at + n, Ordering::Release);
        n
    }

    /// The part filled so far.
    pub(crate) fn filled(&self) -> &[S] {
        let n = self.filled.load(Ordering::Acquire).min(self.len);
        // SAFETY: the first `n` samples lie inside the buffer, were written before the release
        // store that made `n` visible (which the acquire load above saw), and are never written
        // again: `fill_from` writes only past `filled`, which goes back only in `take`, and the
        // buffer is freed or handed back only by `take`, which needs the plane exclusively, so
        // no slice borrowed from it remains.
        unsafe { std::slice::from_raw_parts(self.data.as_ptr(), n) }
    }

    /// The buffer back, for another plane.
    pub(crate) fn into_vec(mut self) -> Vec<S> {
        let taken = self.take();
        taken.into_vec()
    }
}

impl<S> Plane<S> {
    /// Takes the buffer out, leaving the plane empty.
    fn take(&mut self) -> Box<[S]> {
        let (data, len) = (self.data, self.len);
        self.data = NonNull::dangling();
        self.len = 0;
        self.filled.store(0, Ordering::Relaxed);
        // SAFETY: `data` and `len` are the `Box<[S]>` leaked in `new`, or an empty slice at a
        // dangling pointer after an earlier `take`, which a box of no samples may be; either way
        // taken back once, as the plane now holds the empty one. `&mut self` means no slice of
        // the buffer is borrowed.
        unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(data.as_ptr(), len)) }
    }
}

impl<S> Drop for Plane<S> {
    fn drop(&mut self) {
        drop(self.take());
    }
}

#[cfg(test)]
mod tests;
