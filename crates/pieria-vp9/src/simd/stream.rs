//! The rows of a picture written out one after another, as NV12 or its 16-bit kind take them. On x86-64
//! whole cache lines of them go past the processor's caches: the picture is larger than a
//! small processor's caches and isn't read again before they would have dropped it
//! (`docs/decisions/simd.md`).
//!
//! A sample of a plane of bytes is written as it is; one of 16 bits as two bytes, the low one
//! first, of the sample times `1 << up`.

use crate::picture::{Either, Sample};

/// Samples to write: `rows` rows of `width`, which lie `stride` apart in a plane.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rows {
    pub(crate) stride: usize,
    pub(crate) width: usize,
    pub(crate) rows: usize,
    pub(crate) up: u32,
}

impl Rows {
    /// The rows of `plane`, as far as it has them.
    #[inline(always)]
    pub(super) fn of<'a, T>(&self, plane: &'a [T]) -> impl Iterator<Item = &'a [T]> {
        let rows = plane.chunks(self.stride.max(1)).take(self.rows);
        rows.map(|row| row.get(..self.width).unwrap_or(row))
    }

    /// The rows of `to` written with `each` bytes for a sample of a row.
    #[inline(always)]
    pub(super) fn across<'a, T>(
        &self,
        to: &'a mut [u8],
        each: usize,
    ) -> impl Iterator<Item = &'a mut [u8]> {
        to.chunks_exact_mut((self.width * each * size_of::<T>()).max(1))
    }
}

/// Writes the rows `rows` of `from` to `to`, one after another.
pub(crate) fn plain<T: Sample>(from: &[T], rows: Rows, to: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::Sse41::ask().is_some() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::stream::plain(from, rows, to) };
    }
    plain_twin(from, rows, to);
}

/// Writes the rows `rows` of `u` and `v` to `to`, one after another, a sample of `u` and one
/// of `v` by turns.
pub(crate) fn paired<T: Sample>(u: &[T], v: &[T], rows: Rows, to: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::Sse41::ask().is_some() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::stream::paired(u, v, rows, to) };
    }
    paired_twin(u, v, rows, to);
}

/// The samples of `from` into `to`, from sample `done` of the row on.
#[inline(always)]
pub(super) fn plain_rest<T: Sample>(from: &[T], up: u32, to: &mut [u8], done: usize) {
    match T::either(from) {
        Either::Bytes(from) => {
            let rest = to.iter_mut().zip(from).skip(done);
            rest.for_each(|(to, &s)| *to = s);
        }
        Either::Words(from) => {
            let rest = to.as_chunks_mut().0.iter_mut().zip(from).skip(done);
            rest.for_each(|(to, &s)| *to = (s << up).to_le_bytes());
        }
    }
}

/// The samples of `u` and `v` by turns into `to`, from sample `done` of the rows on.
#[inline(always)]
pub(super) fn paired_rest<T: Sample>(u: &[T], v: &[T], up: u32, to: &mut [u8], done: usize) {
    match (T::either(u), T::either(v)) {
        (Either::Bytes(u), Either::Bytes(v)) => {
            let rest = to.as_chunks_mut().0.iter_mut().zip(u.iter().zip(v));
            rest.skip(done).for_each(|(to, (&u, &v))| *to = [u, v]);
        }
        (Either::Words(u), Either::Words(v)) => {
            let rest = to.as_chunks_mut().0.iter_mut().zip(u.iter().zip(v));
            rest.skip(done).for_each(|(to, (&u, &v))| {
                let [[a, b], [c, d]] = [u, v].map(|s| (s << up).to_le_bytes());
                *to = [a, b, c, d];
            });
        }
        _ => {}
    }
}

/// [`plain`] in plain Rust.
pub(crate) fn plain_twin<T: Sample>(from: &[T], rows: Rows, to: &mut [u8]) {
    for (to, from) in rows.across::<T>(to, 1).zip(rows.of(from)) {
        plain_rest(from, rows.up, to, 0);
    }
}

/// [`paired`] in plain Rust.
pub(crate) fn paired_twin<T: Sample>(u: &[T], v: &[T], rows: Rows, to: &mut [u8]) {
    let from = rows.of(u).zip(rows.of(v));
    for (to, (u, v)) in rows.across::<T>(to, 2).zip(from) {
        paired_rest(u, v, rows.up, to, 0);
    }
}

#[cfg(test)]
mod tests;
