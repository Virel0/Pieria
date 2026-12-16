//! A plane filled from the top by the thread decoding its picture while other threads read the
//! part filled so far (`docs/decisions/h264-shared-planes.md`): the one `unsafe` of the crate
//! outside its `simd` module.
//!
//! The bytes below the filled count are written once, before the count is raised past them
//! with release ordering, and never again while the plane lives; a reader takes a slice of them
//! after an acquire load of the count. Filling copies in past the count only, under a lock, so
//! no two threads fill at once and no reader's slice reaches what is being written.

#![allow(unsafe_code)]

use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// A plane's bytes, filled from the start.
#[derive(Debug)]
pub(crate) struct Plane {
    /// The start of the buffer, a `Box<[u8]>` of `len` bytes this plane owns.
    data: NonNull<u8>,
    len: usize,
    /// How many bytes from the start are filled, and final.
    filled: AtomicUsize,
    /// Held while filling, so only one thread fills at a time.
    filling: Mutex<()>,
}

// SAFETY: the buffer is owned by the plane and reached only through `filled` (bytes that are no
// longer written) and `append` (bytes no reader can reach yet, under a lock), so sharing a
// plane between threads, or moving it to another, can't make two threads touch a byte at once
// with one of them writing.
unsafe impl Send for Plane {}
// SAFETY: as for `Send`.
unsafe impl Sync for Plane {}

impl Plane {
    /// A plane in `buffer`, nothing filled: what the buffer held is never read.
    pub(crate) fn new(buffer: Vec<u8>) -> Self {
        let boxed = buffer.into_boxed_slice();
        let len = boxed.len();
        let data = NonNull::from(Box::leak(boxed)).cast::<u8>();
        Self {
            data,
            len,
            filled: AtomicUsize::new(0),
            filling: Mutex::new(()),
        }
    }

    /// How many bytes the plane holds, filled or not.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Copies `bytes` in after the part filled, as many as there is room for, and counts them
    /// as filled. Gives how many it copied.
    pub(crate) fn append(&self, bytes: &[u8]) -> usize {
        let _only = self.filling.lock().unwrap_or_else(PoisonError::into_inner);
        // Only changed under the lock, which this thread holds.
        let at = self.filled.load(Ordering::Relaxed);
        let n = bytes.len().min(self.len.saturating_sub(at));
        if n == 0 {
            return 0;
        }
        // SAFETY: `at + n <= len`, so the `n` bytes from `at` lie inside the buffer, which the
        // plane owns. No reader holds a slice reaching them: readers see `..filled`, and
        // `filled` is `at` until the store below. No other thread writes them: writing takes
        // the lock. `bytes` is borrowed apart from the buffer, which nothing outside the plane
        // can name, so the two don't overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.data.as_ptr().add(at), n);
        }
        self.filled.store(at + n, Ordering::Release);
        n
    }

    /// The part filled so far.
    pub(crate) fn filled(&self) -> &[u8] {
        let n = self.filled.load(Ordering::Acquire).min(self.len);
        // SAFETY: the first `n` bytes lie inside the buffer, were written before the release
        // store that made `n` visible (which the acquire load above saw), and are never written
        // again: `append` writes only past `filled`, which goes back only in `take`, and the
        // buffer is freed or handed back only by `take`, which needs the plane exclusively, so
        // no slice borrowed from it remains.
        unsafe { std::slice::from_raw_parts(self.data.as_ptr(), n) }
    }

    /// The buffer back, for another plane.
    pub(crate) fn into_vec(mut self) -> Vec<u8> {
        let taken = self.take();
        taken.into_vec()
    }

    /// Takes the buffer out, leaving the plane empty.
    fn take(&mut self) -> Box<[u8]> {
        let (data, len) = (self.data, self.len);
        self.data = NonNull::dangling();
        self.len = 0;
        self.filled.store(0, Ordering::Relaxed);
        // SAFETY: `data` and `len` are the `Box<[u8]>` leaked in `new`, or an empty slice at a
        // dangling pointer after an earlier `take`, which a box of no bytes may be; either way
        // taken back once, as the plane now holds the empty one. `&mut self` means no slice of
        // the buffer is borrowed.
        unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(data.as_ptr(), len)) }
    }
}

impl Drop for Plane {
    fn drop(&mut self) {
        drop(self.take());
    }
}

#[cfg(test)]
mod tests;
