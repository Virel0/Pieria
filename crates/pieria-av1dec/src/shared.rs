//! Numbers one thread fills in from the first while others read those that are final: the one
//! `unsafe` of the crate outside its `simd` module (`docs/decisions/av1-cpu-decoder.md`).
//!
//! A buffer is in two parts, split at a count that only grows. The numbers before it are final:
//! any thread reads them through [`Filled`]. Those from it on belong to the buffer's one
//! [`Rest`], which can't be copied and alone reads and writes them, and gives the first of them
//! up by raising the count ([`Rest::publish`]). The count is raised with release ordering after
//! the numbers are written, and read with acquire ordering before they are.

use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::pool::Pool;

/// A buffer whose first numbers are final, and read by any thread.
#[derive(Debug)]
pub(crate) struct Filled<T: Copy> {
    /// The start of the buffer, a `Box<[T]>` of `len` numbers this owns.
    data: NonNull<T>,
    len: usize,
    /// How many numbers from the first are final.
    filled: AtomicUsize,
    /// Where the buffer goes once nobody reads it.
    pool: Option<Pool<T>>,
}

// SAFETY: the buffer is owned by this value. Through it only the numbers before `filled` are
// reached, to read, which nothing writes any more; the others only through the one `Rest`. So
// threads sharing this, or taking it over, can't make two of them touch a number at once with
// one writing. The numbers go between threads, hence the bounds on `T`.
unsafe impl<T: Copy + Send + Sync> Send for Filled<T> {}
// SAFETY: as for `Send`.
unsafe impl<T: Copy + Send + Sync> Sync for Filled<T> {}

impl<T: Copy> Filled<T> {
    /// The numbers that are final.
    #[inline]
    pub(crate) fn filled(&self) -> &[T] {
        let n = self.filled.load(Ordering::Acquire);
        // SAFETY: `filled` never passes `len`, so the first `n` numbers lie inside the buffer,
        // which holds a value in each from the start (`Rest::new`). They were written before
        // the release store that made `n` visible, which the acquire load above saw, and never
        // are again: the one `Rest` gives out only the numbers from the count on, which never
        // goes back. The buffer is freed as this is dropped, which needs it exclusively, so no
        // slice borrowed from it remains.
        unsafe { std::slice::from_raw_parts(self.data.as_ptr(), n) }
    }
}

impl<T: Copy> Drop for Filled<T> {
    fn drop(&mut self) {
        let buffer = std::ptr::slice_from_raw_parts_mut(self.data.as_ptr(), self.len);
        // SAFETY: `data` and `len` are the `Box<[T]>` leaked in `Rest::new`, taken back once,
        // here, as this value goes. `&mut self` means no slice borrowed from this remains, and
        // a `Rest` holds this, so none is left either.
        let buffer = unsafe { Box::from_raw(buffer) };
        if let Some(pool) = &self.pool {
            pool.put(buffer.into_vec());
        }
    }
}

/// The numbers of a buffer that aren't final yet, as a slice; there is one for a buffer.
#[derive(Debug)]
pub(crate) struct Rest<T: Copy> {
    of: Arc<Filled<T>>,
    /// Its first number: `of.filled`, which only this changes.
    from: usize,
}

impl<T: Copy> Rest<T> {
    /// The whole of `buffer`, which goes to `pool` when nobody uses it any more.
    pub(crate) fn new(buffer: Vec<T>, pool: Option<Pool<T>>) -> Self {
        let boxed = buffer.into_boxed_slice();
        let len = boxed.len();
        let data = NonNull::from(Box::leak(boxed)).cast::<T>();
        Self {
            of: Arc::new(Filled {
                data,
                len,
                filled: AtomicUsize::new(0),
                pool,
            }),
            from: 0,
        }
    }

    /// The buffer's final numbers, for others to read as there are more.
    pub(crate) fn shared(&self) -> Arc<Filled<T>> {
        Arc::clone(&self.of)
    }

    /// Makes the first `n` of these numbers final, or as many as there are: they leave this
    /// slice.
    pub(crate) fn publish(&mut self, n: usize) {
        self.from += n.min(self.len());
        self.of.filled.store(self.from, Ordering::Release);
    }
}

impl<T: Copy> Deref for Rest<T> {
    type Target = [T];

    #[inline]
    fn deref(&self) -> &[T] {
        // SAFETY: `from` never passes `len`, so the numbers lie inside the buffer, which holds a
        // value in each from the start and lives as long as `of`. Only `&mut` of this one
        // `Rest` writes them, which can't be while the slice borrows it.
        unsafe {
            std::slice::from_raw_parts(
                self.of.data.as_ptr().add(self.from),
                self.of.len - self.from,
            )
        }
    }
}

impl<T: Copy> DerefMut for Rest<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        // SAFETY: as for `deref`. Nothing else refers to these numbers while the slice lives:
        // `Filled` gives only those before its count, which is `from`, and this one `Rest` of
        // the buffer is borrowed.
        unsafe {
            std::slice::from_raw_parts_mut(
                self.of.data.as_ptr().add(self.from),
                self.of.len - self.from,
            )
        }
    }
}

/// A copy, in a buffer of its own.
impl<T: Copy> Clone for Rest<T> {
    fn clone(&self) -> Self {
        Self::new(self.to_vec(), None)
    }
}

impl<T: Copy> Default for Rest<T> {
    fn default() -> Self {
        Self::new(Vec::new(), None)
    }
}

impl<T: Copy + PartialEq> PartialEq for Rest<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: Copy + Eq> Eq for Rest<T> {}

#[cfg(test)]
impl<T: Copy> FromIterator<T> for Rest<T> {
    fn from_iter<I: IntoIterator<Item = T>>(from: I) -> Self {
        Self::new(from.into_iter().collect(), None)
    }
}

#[cfg(test)]
impl<'a, T: Copy> IntoIterator for &'a mut Rest<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

#[cfg(test)]
mod tests;
