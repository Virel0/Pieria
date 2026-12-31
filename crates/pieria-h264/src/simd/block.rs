//! A square block's samples written where they lie in a plane: `W` rows of `W` samples, a
//! stride apart, from a prediction, from the mean of two, or straight from a reference
//! picture's rows. The rows are checked to lie in the plane once, by [`Window`], and then
//! written with nothing asked of the plane's length row after row; the compiler makes a row's
//! copy one load and one store, and a row's means one rounding average, where a row is as
//! wide as a register. The twins do the same by indexing the slice, and also where the rows
//! don't all fit: they write the rows that do, as the code before these did.

use super::window::Window;
use crate::mc::interp::Src;
use crate::sample::{Kernels, Sample};

/// The first `W` rows of `p`, rows `P` apart, each one's first `W` samples; `None` where `p`
/// doesn't hold them.
#[inline(always)]
pub(super) fn rows_of<S, const W: usize, const P: usize>(p: &[S]) -> Option<&[[S; P]; W]> {
    p.as_chunks::<P>().0.first_chunk::<W>()
}

/// Writes the `W` by `W` block of the prediction `p`, whose rows are `P` apart, over the rows
/// of `plane` from `first`, `stride` apart. Where the rows don't all lie in the plane, those
/// that do are written ([`put_twin`]).
#[inline(always)]
pub(crate) fn put_of<S: Sample, const W: usize, const P: usize>(
    plane: &mut [S],
    first: usize,
    stride: usize,
    p: &[S],
) {
    let Some(rows) = rows_of::<S, W, P>(p) else {
        return put_twin_of::<S, W, P>(plane, first, stride, p);
    };
    let Some(mut w) = Window::<W, W, &mut [S]>::new(plane, first, stride) else {
        return put_twin_of::<S, W, P>(plane, first, stride, p);
    };
    for (i, row) in rows.iter().enumerate() {
        if let Some(samples) = row.first_chunk::<W>() {
            w.put(i, 0, *samples);
        }
    }
}

/// Writes the means, rounded up, of the `W` by `W` blocks of the predictions `p0` and `p1`
/// (8-273 with the default weights), as [`put`] writes one.
#[inline(always)]
pub(crate) fn put_mean_of<S: Kernels, const W: usize, const P: usize>(
    plane: &mut [S],
    first: usize,
    stride: usize,
    (p0, p1): (&[S], &[S]),
) {
    let (Some(rows0), Some(rows1)) = (rows_of::<S, W, P>(p0), rows_of::<S, W, P>(p1)) else {
        return put_mean_twin_of::<S, W, P>(plane, first, stride, (p0, p1));
    };
    let Some(mut w) = Window::<W, W, &mut [S]>::new(plane, first, stride) else {
        return put_mean_twin_of::<S, W, P>(plane, first, stride, (p0, p1));
    };
    for (i, (r0, r1)) in rows0.iter().zip(rows1).enumerate() {
        if let (Some(a), Some(b)) = (r0.first_chunk::<W>(), r1.first_chunk::<W>()) {
            w.put(i, 0, S::means(a, b));
        }
    }
}

/// The means of two rows, each rounded up. A row of 16 is a loop the compiler makes one
/// rounding average of; a narrower one, which it would work a sample at a time, is worked as
/// one 64-bit number: `(a | b) - ((a ^ b) >> 1)` is the mean rounded up, and with the shift's
/// bits kept from crossing into the sample below, every sample of the word is its own. x86-64
/// has an instruction for the word too.
#[inline(always)]
pub(crate) fn mean<const W: usize>(a: &[u8; W], b: &[u8; W]) -> [u8; W] {
    let mut out = [0; W];
    if W > 8 {
        for ((o, &x), &z) in out.iter_mut().zip(a).zip(b) {
            *o = ((u16::from(x) + u16::from(z) + 1) >> 1) as u8;
        }
        return out;
    }
    let word = |row: &[u8; W]| {
        let mut bytes = [0u8; 8];
        for (d, &s) in bytes.iter_mut().zip(row) {
            *d = s;
        }
        u64::from_le_bytes(bytes)
    };
    let (x, z) = (word(a), word(b));
    for (o, m) in out.iter_mut().zip(mean_word(x, z).to_le_bytes()) {
        *o = m;
    }
    out
}

/// The means of the eight bytes of `x` and of `z`, each rounded up.
#[inline(always)]
fn mean_word(x: u64, z: u64) -> u64 {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse2() {
        return super::x86::mean_word(x, z);
    }
    mean_word_twin(x, z)
}

/// [`mean_word`] in plain Rust: its twin.
#[inline(always)]
pub(super) fn mean_word_twin(x: u64, z: u64) -> u64 {
    (x | z) - (((x ^ z) >> 1) & 0x7F7F_7F7F_7F7F_7F7F)
}

/// Copies the `W` by `W` block of `src` (its sample at row 0 and column 0 the block's first)
/// over the rows of `plane` from `first`, `stride` apart: a prediction at a whole-sample
/// vector (8-246, 8-266 at fraction 0), with no copy between: each row is read through a
/// window of the reference and written through one of the plane. Says whether it did; it
/// writes nothing where a row would pass the end of `plane` or of `src`'s samples, or the rows
/// of either would overlap.
#[inline(always)]
pub(crate) fn copy_of<S: Sample, const W: usize>(
    plane: &mut [S],
    first: usize,
    stride: usize,
    src: Src<'_, S>,
) -> bool {
    let windows = (
        Window::<W, W, &[S]>::over(src.data, src.origin, src.stride),
        Window::<W, W, &mut [S]>::new(plane, first, stride),
    );
    let (Some(from), Some(mut to)) = windows else {
        return false;
    };
    for i in 0..W {
        to.put(i, 0, from.row(i));
    }
    true
}

/// Writes the means, rounded up, of the `W` by `W` blocks of `a` and `b` over the rows of
/// `plane` from `first`, `stride` apart: two predictions at whole-sample vectors averaged
/// (8-273 with the default weights) with no copy between, as [`copy_of`] writes one. Says
/// whether it did; it writes nothing where a row would pass the end of `plane` or of either
/// block's samples, or the rows of any would overlap.
#[inline(always)]
pub(crate) fn mean_of<S: Kernels, const W: usize>(
    plane: &mut [S],
    first: usize,
    stride: usize,
    (a, b): (Src<'_, S>, Src<'_, S>),
) -> bool {
    let windows = (
        Window::<W, W, &[S]>::over(a.data, a.origin, a.stride),
        Window::<W, W, &[S]>::over(b.data, b.origin, b.stride),
        Window::<W, W, &mut [S]>::new(plane, first, stride),
    );
    let (Some(a), Some(b), Some(mut to)) = windows else {
        return false;
    };
    for i in 0..W {
        to.put(i, 0, S::means(&a.row(i), &b.row(i)));
    }
    true
}

/// Copies the `W` by `W` block of `src` into the prediction `p`, whose rows are `P` apart:
/// [`copy`] to a prediction, for a block another will be averaged or weighted with. Says
/// whether it did; it writes nothing where a row would pass the end of `src`'s samples, its
/// rows would overlap, or `p` doesn't hold `W` rows of `W` samples.
#[inline(always)]
pub(crate) fn lift_of<S: Sample, const W: usize, const P: usize>(
    p: &mut [S],
    src: Src<'_, S>,
) -> bool {
    let from = Window::<W, W, &[S]>::over(src.data, src.origin, src.stride);
    let rows = p.as_chunks_mut::<P>().0.first_chunk_mut::<W>();
    let (Some(from), Some(rows), true) = (from, rows, P >= W) else {
        return false;
    };
    for (i, row) in rows.iter_mut().enumerate() {
        if let Some(samples) = row.first_chunk_mut::<W>() {
            *samples = from.row(i);
        }
    }
    true
}

/// [`lift`] in plain Rust: the same asked first, then each sample copied by its index. Its
/// twin.
pub(crate) fn lift_twin_of<S: Sample, const W: usize, const P: usize>(
    p: &mut [S],
    src: Src<'_, S>,
) -> bool {
    let fits = square_fits::<W>(src.data.len(), src.origin, src.stride);
    if !fits || P < W || p.len() / P < W {
        return false;
    }
    for r in 0..W {
        for c in 0..W {
            let sample = src.data.get(src.at(r, c)).copied().unwrap_or_default();
            if let Some(d) = p.get_mut(r * P + c) {
                *d = sample;
            }
        }
    }
    true
}

/// Whether `W` rows of `W` samples, `stride` apart from `first`, lie within `len` samples
/// with no two sharing a sample: what a [`Window`] asks, worked out apart for the twin.
fn square_fits<const W: usize>(len: usize, first: usize, stride: usize) -> bool {
    let end = W
        .checked_sub(1)
        .and_then(|n| n.checked_mul(stride))
        .and_then(|n| n.checked_add(first))
        .and_then(|n| n.checked_add(W));
    stride >= W && end.is_some_and(|end| end <= len)
}

/// [`put`] in plain Rust, a row at a time from what is left of the plane; a row that doesn't
/// fit ends it. Its twin.
pub(crate) fn put_twin_of<S: Sample, const W: usize, const P: usize>(
    plane: &mut [S],
    first: usize,
    stride: usize,
    p: &[S],
) {
    let mut rest = plane.get_mut(first..).unwrap_or_default();
    for row in p.as_chunks::<P>().0.iter().take(W) {
        let from = std::mem::take(&mut rest);
        let (Some(dst), Some(samples)) = (from.first_chunk_mut::<W>(), row.first_chunk::<W>())
        else {
            return;
        };
        *dst = *samples;
        rest = from.get_mut(stride..).unwrap_or_default();
    }
}

/// [`put_mean`] in plain Rust, as [`put_twin`]. Its twin.
pub(crate) fn put_mean_twin_of<S: Sample, const W: usize, const P: usize>(
    plane: &mut [S],
    first: usize,
    stride: usize,
    (p0, p1): (&[S], &[S]),
) {
    let (rows0, rows1) = (p0.as_chunks::<P>().0, p1.as_chunks::<P>().0);
    let mut rest = plane.get_mut(first..).unwrap_or_default();
    for (r0, r1) in rows0.iter().zip(rows1).take(W) {
        let from = std::mem::take(&mut rest);
        let (Some(dst), Some(a), Some(b)) = (
            from.first_chunk_mut::<W>(),
            r0.first_chunk::<W>(),
            r1.first_chunk::<W>(),
        ) else {
            return;
        };
        for ((o, &x), &z) in dst.iter_mut().zip(a).zip(b) {
            *o = x.mean(z);
        }
        rest = from.get_mut(stride..).unwrap_or_default();
    }
}

/// [`copy`] in plain Rust: the same rows asked for first, then each sample copied by its
/// index. Its twin.
pub(crate) fn copy_twin_of<S: Sample, const W: usize>(
    plane: &mut [S],
    first: usize,
    stride: usize,
    src: Src<'_, S>,
) -> bool {
    if !square_fits::<W>(plane.len(), first, stride)
        || !square_fits::<W>(src.data.len(), src.origin, src.stride)
    {
        return false;
    }
    for r in 0..W {
        for c in 0..W {
            let sample = src.data.get(src.at(r, c)).copied().unwrap_or_default();
            if let Some(d) = plane.get_mut(first + r * stride + c) {
                *d = sample;
            }
        }
    }
    true
}

/// [`put_of`] at 8 bits.
#[inline(always)]
pub(crate) fn put<const W: usize, const P: usize>(
    plane: &mut [u8],
    first: usize,
    stride: usize,
    p: &[u8],
) {
    put_of::<u8, W, P>(plane, first, stride, p);
}

/// [`put_mean_of`] at 8 bits.
#[inline(always)]
pub(crate) fn put_mean<const W: usize, const P: usize>(
    plane: &mut [u8],
    first: usize,
    stride: usize,
    (p0, p1): (&[u8], &[u8]),
) {
    put_mean_of::<u8, W, P>(plane, first, stride, (p0, p1));
}

/// [`put_twin_of`] at 8 bits.
#[inline(always)]
pub(crate) fn put_twin<const W: usize, const P: usize>(
    plane: &mut [u8],
    first: usize,
    stride: usize,
    p: &[u8],
) {
    put_twin_of::<u8, W, P>(plane, first, stride, p);
}

/// [`put_mean_twin_of`] at 8 bits.
#[inline(always)]
pub(crate) fn put_mean_twin<const W: usize, const P: usize>(
    plane: &mut [u8],
    first: usize,
    stride: usize,
    (p0, p1): (&[u8], &[u8]),
) {
    put_mean_twin_of::<u8, W, P>(plane, first, stride, (p0, p1));
}

/// [`copy_of`] at 8 bits.
#[inline(always)]
pub(crate) fn copy<const W: usize>(
    plane: &mut [u8],
    first: usize,
    stride: usize,
    src: Src<'_>,
) -> bool {
    copy_of::<u8, W>(plane, first, stride, src)
}

/// [`copy_twin_of`] at 8 bits.
#[inline(always)]
pub(crate) fn copy_twin<const W: usize>(
    plane: &mut [u8],
    first: usize,
    stride: usize,
    src: Src<'_>,
) -> bool {
    copy_twin_of::<u8, W>(plane, first, stride, src)
}

/// [`lift_of`] at 8 bits.
#[inline(always)]
pub(crate) fn lift<const W: usize, const P: usize>(p: &mut [u8], src: Src<'_>) -> bool {
    lift_of::<u8, W, P>(p, src)
}

/// [`lift_twin_of`] at 8 bits.
#[inline(always)]
pub(crate) fn lift_twin<const W: usize, const P: usize>(p: &mut [u8], src: Src<'_>) -> bool {
    lift_twin_of::<u8, W, P>(p, src)
}

#[cfg(test)]
mod tests;
