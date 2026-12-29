//! A plane of samples decoded in place by one thread while other threads read the part it has
//! finished: what decoders that work on several pictures at once keep their pictures in
//! (`docs/decisions/h264-shared-planes.md` has the reasons).
//!
//! A buffer is split once into its two ends. [`Rest`], which can't be copied, holds the samples not
//! handed on yet, for the thread decoding the frame to read and write as it likes. [`Plane`]
//! gives slices of those handed on, to any thread. Handing samples on takes them from the front
//! of the first, which then can't reach them again, before the count the second reads goes past
//! them with release ordering; a reader takes its slice after an acquire load of that count. So no
//! sample is ever reached from both ends, and what a reader sees was written before it looked.
//!
//! The samples, bytes or two bytes each, are plain numbers with no padding and nothing to drop.

#![allow(unsafe_code)]

use std::marker::PhantomData;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A plane's buffer, shared by its two ends and freed with the last of them.
#[derive(Debug)]
struct Buffer<S> {
    /// The start of a `Box<[S]>` of `len` samples, which this owns.
    data: NonNull<S>,
    len: usize,
    /// How many samples from the start are handed on, and final.
    done: AtomicUsize,
}

// SAFETY: the buffer's samples are reached only through `Plane` (those before `done`, which are no
// longer written) and `Rest` (those from it on, which only the one `Rest` reaches), so sharing
// the buffer between threads, or freeing it on another, can't make two threads touch a sample at
// once with one of them writing. `S` itself may go to another thread, and be read from several.
unsafe impl<S: Send + Sync> Send for Buffer<S> {}
// SAFETY: as for `Send`.
unsafe impl<S: Send + Sync> Sync for Buffer<S> {}

impl<S> Buffer<S> {
    /// Takes the samples out, leaving none.
    fn take(&mut self) -> Box<[S]> {
        let (data, len) = (self.data, self.len);
        self.data = NonNull::dangling();
        self.len = 0;
        // SAFETY: `data` and `len` are the `Box<[S]>` leaked in `split`, or an empty slice at a
        // dangling pointer after an earlier `take`, which a box of no samples may be; either way
        // taken back once, as the buffer now holds the empty one. `&mut self` means neither end
        // is left, as both keep the buffer alive, and so no slice either of them gave.
        unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(data.as_ptr(), len)) }
    }
}

impl<S> Drop for Buffer<S> {
    fn drop(&mut self) {
        drop(self.take());
    }
}

/// The readers' end of a plane: the samples handed on so far.
#[derive(Debug)]
pub struct Plane<S = u8>(Arc<Buffer<S>>);

impl<S> Default for Plane<S> {
    /// A plane of no samples.
    fn default() -> Self {
        split(Vec::new()).0
    }
}

impl<S> Plane<S> {
    /// The samples handed on so far, from the plane's first.
    #[inline(always)]
    pub fn done(&self) -> &[S] {
        let n = self.0.done.load(Ordering::Acquire);
        // SAFETY: `done` only ever holds how many samples `Rest::hand_on` has given up, at most
        // the buffer's. They lie inside it, held samples when it was given, were last written
        // before the release store that made `n` visible (which the acquire load above saw), and
        // aren't written again, as the `Rest` starts after them. The buffer lives as long as
        // `self`, from which the slice is borrowed.
        unsafe { std::slice::from_raw_parts(self.0.data.as_ptr(), n) }
    }

    /// The buffer back, for another plane; `None` while the other end is still held.
    pub fn into_vec(self) -> Option<Vec<S>> {
        Some(Arc::into_inner(self.0)?.take().into_vec())
    }
}

/// The decoding thread's end of a plane: the samples not handed on yet, which it alone reaches.
///
/// It takes no samples that live shorter than its plane's:
///
/// ```compile_fail
/// fn shorter<'a>(rest: pieria_planes::Rest<&'static str>) -> pieria_planes::Rest<&'a str> {
///     rest
/// }
/// ```
#[derive(Debug)]
pub struct Rest<S = u8> {
    /// The first of them, and how many there are to the buffer's end.
    start: NonNull<S>,
    len: usize,
    /// Keeps the samples alive; none for a plane of none.
    buffer: Option<Arc<Buffer<S>>>,
    /// Makes `S` stand for exactly one type, as `&mut [S]` does. Without it a `Rest<&'static str>`
    /// would pass for one of a shorter lifetime, and take samples that its [`Plane`] outlives.
    exact: PhantomData<*mut S>,
}

// SAFETY: a `Rest` is the only way to its samples, as a `&mut [S]` would be, which may go to
// another thread where `S` may; the buffer it shares may as well.
unsafe impl<S: Send + Sync> Send for Rest<S> {}
// SAFETY: a shared `Rest` gives only shared slices of its samples.
unsafe impl<S: Send + Sync> Sync for Rest<S> {}

/// The two ends of the plane in `buffer`, nothing handed on yet.
pub fn split<S>(buffer: Vec<S>) -> (Plane<S>, Rest<S>) {
    let boxed = buffer.into_boxed_slice();
    let len = boxed.len();
    let start = NonNull::from(Box::leak(boxed)).cast::<S>();
    let buffer = Arc::new(Buffer {
        data: start,
        len,
        done: AtomicUsize::new(0),
    });
    let rest = Rest {
        start,
        len,
        buffer: Some(Arc::clone(&buffer)),
        exact: PhantomData,
    };
    (Plane(buffer), rest)
}

impl<S> Rest<S> {
    /// Hands on the first `n` samples (all of them, for `n` past the end), for good: this end
    /// starts after them from now on.
    pub fn hand_on(&mut self, n: usize) {
        let n = n.min(self.len);
        // SAFETY: `n` is at most `len`, so the new start lies inside the buffer or at its end.
        self.start = unsafe { self.start.add(n) };
        self.len -= n;
        if let Some(buffer) = &self.buffer {
            // This end holds the buffer's last `len`, and `&mut self` means no slice it gave of
            // those before them is left.
            buffer.done.store(buffer.len - self.len, Ordering::Release);
        }
    }
}

impl<S> Default for Rest<S> {
    /// A plane of no samples.
    fn default() -> Self {
        Self {
            start: NonNull::dangling(),
            len: 0,
            buffer: None,
            exact: PhantomData,
        }
    }
}

impl<S> From<Vec<S>> for Rest<S> {
    /// A plane no other thread reads while it is decoded.
    fn from(buffer: Vec<S>) -> Self {
        split(buffer).1
    }
}

impl<S> std::ops::Deref for Rest<S> {
    type Target = [S];

    #[inline(always)]
    fn deref(&self) -> &[S] {
        // SAFETY: the `len` samples from `start` are the buffer's last, which `buffer` keeps alive
        // and which held samples when it was given, or none at a dangling pointer. Only this
        // end reaches them: a `Plane` gives those before `done`, which is where they start or,
        // before `hand_on` stores it, less. `&self` keeps this end from writing them.
        unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.len) }
    }
}

impl<S> std::ops::DerefMut for Rest<S> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [S] {
        // SAFETY: as for `deref`; `&mut self` makes this the only slice of them.
        unsafe { std::slice::from_raw_parts_mut(self.start.as_ptr(), self.len) }
    }
}

#[cfg(test)]
mod tests;
