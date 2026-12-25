//! Numbers a thread fills in from the first while others read those that are final: the one
//! `unsafe` of the crate outside its `simd` module (`docs/decisions/av1-cpu-decoder.md`).
//!
//! A buffer is in two parts, split at a count that only grows. The numbers before it are final:
//! any thread reads them through [`Filled`]. Those from it on belong to the buffer's [`Rest`],
//! which can't be copied and alone reads and writes them, and gives the first of them up by
//! raising the count ([`Rest::publish`]). The count is raised with release ordering after the
//! numbers are written, and read with acquire ordering before they are.
//!
//! A `Rest` may be cut in two ([`Rest::split_off`]), each with numbers of its own that no other
//! holds, so that several threads write a buffer at once, each its part, and put together again
//! ([`Rest::join`]). Only the one that holds the first numbers not final yet raises the count,
//! once it has read it with acquire ordering too: whoever sees the count it stores then also
//! sees the numbers before its own, which another thread may have made final.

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
// reached, to read, which nothing writes any more; each of the others only through the one
// `Rest` that holds it. So threads sharing this, or taking it over, can't make two of them
// touch a number at once with one writing. The numbers go between threads, hence the bounds
// on `T`.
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
        // the release store that made `n` visible, which the acquire load above saw: the last
        // of them by the thread that stored it, and those before by threads whose own stores
        // it had acquired (`Rest::publish`). They never are again: a `Rest` gives out only
        // numbers from the count on, which never goes back. The buffer is freed as this is dropped, which needs it exclusively, so no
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

/// Numbers of a buffer that aren't final yet, as a slice: all of them, or after
/// [`Rest::split_off`] some that no other `Rest` of the buffer holds.
#[derive(Debug)]
pub(crate) struct Rest<T: Copy> {
    of: Arc<Filled<T>>,
    /// Its first number, and the one after its last. For the `Rest` that holds the buffer's
    /// first numbers not final yet, `from` is `of.filled`, which only that one changes.
    from: usize,
    to: usize,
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
            to: len,
        }
    }

    /// The buffer's final numbers, for others to read as there are more.
    pub(crate) fn shared(&self) -> Arc<Filled<T>> {
        Arc::clone(&self.of)
    }

    /// Makes the first `n` of these numbers final, or as many as there are: they leave this
    /// slice. Only where it holds the buffer's first numbers that aren't final: another does
    /// nothing, as those before its own are not its to give up.
    pub(crate) fn publish(&mut self, n: usize) {
        // Only the `Rest` whose numbers start at the count changes it, and of those only one
        // has any: no other thread stores the count between this load and the store below.
        // Acquired, as the part before may be another thread's, that made it final and never
        // met this one: the store below then says that its numbers are written as well.
        let n = n.min(self.len());
        if n == 0 || self.of.filled.load(Ordering::Acquire) != self.from {
            return;
        }
        self.from += n;
        self.of.filled.store(self.from, Ordering::Release);
    }

    /// Keeps the first `n` of these numbers, or as many as there are, and gives the others as
    /// a `Rest` of their own.
    pub(crate) fn split_off(&mut self, n: usize) -> Self {
        let at = self.from + n.min(self.len());
        let others = Self {
            of: Arc::clone(&self.of),
            from: at,
            to: self.to,
        };
        self.to = at;
        others
    }

    /// Takes over the numbers of `next`, if they are the same buffer's and follow these;
    /// gives `next` back if not.
    pub(crate) fn join(&mut self, next: Self) -> Result<(), Self> {
        if !Arc::ptr_eq(&self.of, &next.of) || self.to != next.from {
            return Err(next);
        }
        self.to = next.to;
        Ok(())
    }
}

impl<T: Copy> Deref for Rest<T> {
    type Target = [T];

    #[inline]
    fn deref(&self) -> &[T] {
        // SAFETY: `from` never passes `to`, nor `to` the buffer's length, so the numbers lie
        // inside the buffer, which holds a value in each from the start and lives as long as
        // `of`. No other `Rest` holds them (see `deref_mut`), and only `&mut` of this one
        // writes them, which can't be while the slice borrows it.
        unsafe {
            std::slice::from_raw_parts(self.of.data.as_ptr().add(self.from), self.to - self.from)
        }
    }
}

impl<T: Copy> DerefMut for Rest<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        // SAFETY: as for `deref`. Nothing else refers to these numbers while the slice lives.
        // The buffer's `Rest`s hold ranges that don't overlap: `new` makes one of the whole
        // buffer, `split_off` cuts one's range in two, `join` makes one of two ranges that
        // touch, taking the other `Rest`, and `publish` shortens a range from its start; none
        // can be copied. `Filled` gives only the numbers before its count, which is never past
        // the start of any range: it is the start of the first one whenever it is stored, and
        // the others start further on. And this `Rest` is borrowed.
        unsafe {
            std::slice::from_raw_parts_mut(
                self.of.data.as_ptr().add(self.from),
                self.to - self.from,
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
