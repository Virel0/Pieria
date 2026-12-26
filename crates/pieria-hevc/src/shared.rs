//! Numbers filled in from the first by the thread decoding their picture while other threads
//! read those filled so far (`docs/decisions/h264-shared-planes.md`, with the difference that
//! the filling thread writes its results in place, not a copy of them): the one `unsafe` of the
//! crate outside its `simd` module.
//!
//! The numbers below the filled count are written before the count is raised past them with
//! release ordering, and never again while the [`Filled`] lives; a reader takes a slice of them
//! after an acquire load of the count. Filling reads the count and writes past it under one
//! lock, so no two threads fill at once, and no reader's slice reaches what is being written.

#![allow(unsafe_code)]

use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// Bytes in a line of the processor's caches.
const CACHE_LINE: usize = 64;

/// How many numbers of a buffer [`Filled::aligned`] leaves out, to start with a cache line.
pub(crate) const fn spare_for_line<T>() -> usize {
    CACHE_LINE / size_of::<T>()
}

/// Numbers filled in from the first.
#[derive(Debug)]
pub(crate) struct Filled<T: Copy> {
    /// The first of `len` numbers in a buffer this owns.
    data: NonNull<T>,
    len: usize,
    /// How many numbers of the buffer, a `Box<[T]>`, lie before those, and how many it has.
    before: usize,
    whole: usize,
    /// How many numbers from the first are filled in, and final.
    filled: AtomicUsize,
    /// Held while filling, so only one thread fills at a time.
    filling: Mutex<()>,
}

// SAFETY: the buffer is owned by this value and reached only through `filled` (numbers no longer
// written) and `fill` (numbers no reader can reach yet, under a lock), so sharing it between
// threads, or moving it to another, can't make two threads touch a number at once with one of
// them writing. The numbers themselves go between threads, hence the bounds on `T`.
unsafe impl<T: Copy + Send + Sync> Send for Filled<T> {}
// SAFETY: as for `Send`.
unsafe impl<T: Copy + Send + Sync> Sync for Filled<T> {}

impl<T: Copy> Filled<T> {
    /// Room for the numbers of `buffer`, none filled in: what the buffer held is never read
    /// but by [`Filled::fill`]'s caller.
    pub(crate) fn new(buffer: Vec<T>) -> Self {
        let len = buffer.len();
        Self::within(buffer, 0, len)
    }

    /// As [`Filled::new`], for as many numbers as `buffer` has but [`spare_for_line`], the first
    /// at the start of a line of the processor's caches.
    pub(crate) fn aligned(buffer: Vec<T>) -> Self {
        let spare = spare_for_line::<T>().min(buffer.len());
        let before = buffer.as_ptr().align_offset(CACHE_LINE);
        let len = buffer.len() - spare;
        // Where the place can't be told, the buffer's own start does.
        Self::within(buffer, if before <= spare { before } else { 0 }, len)
    }

    /// Room for `len` numbers of `buffer` from `before` on, or as many of them as it has.
    fn within(buffer: Vec<T>, before: usize, len: usize) -> Self {
        let boxed = buffer.into_boxed_slice();
        let whole = boxed.len();
        let before = before.min(whole);
        let data = NonNull::from(Box::leak(boxed)).cast::<T>();
        Self {
            // SAFETY: `before` is at most the buffer's length, so the place is in the buffer or
            // just past its end.
            data: unsafe { data.add(before) },
            len: len.min(whole - before),
            before,
            whole,
            filled: AtomicUsize::new(0),
            filling: Mutex::new(()),
        }
    }

    /// Has `write` fill in the numbers from the first not filled in yet up to `to`, or the
    /// last, then counts them as filled in; it is given where they start and the numbers,
    /// holding anything. Nothing happens if they are filled in already. `write` mustn't fill
    /// the same numbers itself.
    pub(crate) fn fill(&self, to: usize, write: impl FnOnce(usize, &mut [T])) {
        let _only = self.filling.lock().unwrap_or_else(PoisonError::into_inner);
        // Only changed under the lock, which this thread holds.
        let at = self.filled.load(Ordering::Relaxed);
        let to = to.min(self.len);
        if to <= at {
            return;
        }
        // SAFETY: `at < to <= len`, so the numbers lie inside the buffer, which this owns, and
        // hold values, as the buffer came from a `Vec` full of them. Nothing else refers to them
        // while the slice lives: readers get only the numbers before `filled`, which is `at`
        // until the store below; another filler waits for the lock; and taking the buffer back
        // needs `&mut self`. `write` can't keep the slice, whose lifetime it doesn't choose.
        let room = unsafe { std::slice::from_raw_parts_mut(self.data.as_ptr().add(at), to - at) };
        // Should `write` panic, the count stays and the numbers are never read.
        write(at, room);
        self.filled.store(to, Ordering::Release);
    }

    /// The numbers filled in so far.
    #[inline]
    pub(crate) fn filled(&self) -> &[T] {
        let n = self.filled.load(Ordering::Acquire);
        // SAFETY: `filled` never passes `len`, so the first `n` numbers lie inside the buffer.
        // They were written before the release store that made `n` visible (which the acquire
        // load above saw), and are never written again: `fill` writes only past the count,
        // which goes back only in `take`. The buffer is freed or handed back only by `take`,
        // which needs this exclusively, so no slice borrowed from it remains.
        unsafe { std::slice::from_raw_parts(self.data.as_ptr(), n) }
    }

    /// The buffer back, for other numbers.
    pub(crate) fn into_vec(mut self) -> Vec<T> {
        self.take().into_vec()
    }

    /// Takes the buffer out, leaving none.
    fn take(&mut self) -> Box<[T]> {
        // SAFETY: `data` is `before` numbers into its buffer, or dangling with none before it.
        let data = unsafe { self.data.sub(self.before) };
        let whole = self.whole;
        self.data = NonNull::dangling();
        (self.len, self.before, self.whole) = (0, 0, 0);
        self.filled.store(0, Ordering::Relaxed);
        // SAFETY: `data` and `whole` are the `Box<[T]>` leaked in `within`, or an empty slice at a
        // dangling pointer after an earlier `take`, which a box of nothing may be; either way
        // taken back once, as this now holds the empty one. `&mut self` means no slice of the
        // buffer is borrowed.
        unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(data.as_ptr(), whole)) }
    }
}

impl<T: Copy> Drop for Filled<T> {
    fn drop(&mut self) {
        drop(self.take());
    }
}

#[cfg(test)]
mod tests;
