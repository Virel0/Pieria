//! Weighted sample prediction (8.4.2.3.2) of a square block, written where it lies in a
//! plane: each sample is `((a * w0 + b * w1 + round) >> shift) + offset`, clipped to its bits,
//! with `a` and `b` the two predictions' samples. Formula 8-273 for two predictions is that
//! as it stands; 8-271 and 8-272 for one are that with the other's weight 0. The vector code
//! works the two products and their sum in 32-bit lanes with one multiply-and-add, which is
//! exact for weights of 16 bits; the twin does the same a sample at a time.

use super::window::Window;
use crate::sample::Sample;
use crate::weights::Weight;

#[cfg(target_arch = "aarch64")]
use super::aarch64::{self as arch, has_neon as has_vectors};
#[cfg(target_arch = "x86_64")]
use super::x86::{self as arch, has_sse2 as has_vectors};

/// What weights a block's samples: see the module's notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mix {
    /// The weights of the first and of the second prediction.
    pub(crate) w: [i16; 2],
    /// Added before the shift: at most `1 << 15`, and not negative.
    pub(crate) round: i32,
    /// The shift down: at most 16.
    pub(crate) shift: u32,
    /// Added after it: within 21 bits.
    pub(crate) offset: i32,
}

/// The largest `logWD` a [`Mix`] is made for; the syntax gives 7 at most (7.4.3.2).
const MOST_LOG_WD: u32 = 15;

/// The largest offset, either way, a [`Mix`] is made for; the syntax gives 8 bits, and samples
/// of 10 bits take it times 4.
const MOST_OFFSET: i32 = 1 << 20;

impl Mix {
    /// Two predictions weighted by `wt` (8-273); `None` for weights, a `logWD` or offsets
    /// past what the syntax can give, which the scalar code is left to.
    pub(crate) fn two(wt: &Weight) -> Option<Self> {
        let [w0, w1] = wt.w;
        let [o0, o1] = wt.o;
        let fit = |o: i32| (-MOST_OFFSET..=MOST_OFFSET).contains(&o);
        if wt.log_wd > MOST_LOG_WD || !fit(o0) || !fit(o1) {
            return None;
        }
        Some(Self {
            w: [i16::try_from(w0).ok()?, i16::try_from(w1).ok()?],
            round: 1 << wt.log_wd,
            shift: wt.log_wd + 1,
            offset: (o0 + o1 + 1) >> 1,
        })
    }

    /// The prediction of list `list` (0 or 1) alone weighted by `wt` (8-271, 8-272), as the
    /// first of the two samples if `list` is 0 and the second otherwise; `None` as for
    /// [`Mix::two`].
    pub(crate) fn one(wt: &Weight, list: usize) -> Option<Self> {
        let w = i16::try_from(wt.w.get(list).copied()?).ok()?;
        let o = wt.o.get(list).copied()?;
        if wt.log_wd > MOST_LOG_WD || !(-MOST_OFFSET..=MOST_OFFSET).contains(&o) {
            return None;
        }
        Some(Self {
            w: if list == 0 { [w, 0] } else { [0, w] },
            round: (1 << wt.log_wd) >> 1,
            shift: wt.log_wd,
            offset: o,
        })
    }

    /// One sample from the two predictions' `a` and `b`.
    #[inline]
    pub(crate) fn sample<S: Sample>(&self, a: S, b: S) -> S {
        let [w0, w1] = self.w;
        let sum = a.int() * i32::from(w0) + b.int() * i32::from(w1) + self.round;
        S::clip((sum >> self.shift) + self.offset)
    }
}

/// Writes the `W` by `W` block of the predictions `p0` and `p1`, whose rows are `P` apart,
/// weighted by `m`, over the rows of `plane` from `first`, `stride` apart. Where the rows
/// don't all lie in the plane, those that do are written ([`put_mixed_twin`]).
#[inline(always)]
pub(crate) fn put_mixed<const W: usize, const P: usize>(
    plane: &mut [u8],
    first: usize,
    stride: usize,
    (p0, p1): (&[u8], &[u8]),
    m: &Mix,
) {
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    if has_vectors() {
        let rows = (
            p0.as_chunks::<P>().0.first_chunk::<W>(),
            p1.as_chunks::<P>().0.first_chunk::<W>(),
        );
        if let (Some(rows0), Some(rows1)) = rows
            && let Some(mut to) = Window::<W, W>::new(plane, first, stride)
        {
            return arch::put_mixed(&mut to, (rows0, rows1), m);
        }
    }
    put_mixed_twin::<W, P>(plane, first, stride, (p0, p1), m);
}

/// [`put_mixed`] in plain Rust, a row at a time from what is left of the plane; a row that
/// doesn't fit ends it. Its twin.
pub(crate) fn put_mixed_twin_of<S: Sample, const W: usize, const P: usize>(
    plane: &mut [S],
    first: usize,
    stride: usize,
    (p0, p1): (&[S], &[S]),
    m: &Mix,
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
            *o = m.sample(x, z);
        }
        rest = from.get_mut(stride..).unwrap_or_default();
    }
}

/// [`put_mixed_twin_of`] at 8 bits.
pub(crate) fn put_mixed_twin<const W: usize, const P: usize>(
    plane: &mut [u8],
    first: usize,
    stride: usize,
    p: (&[u8], &[u8]),
    m: &Mix,
) {
    put_mixed_twin_of::<u8, W, P>(plane, first, stride, p, m);
}

#[cfg(test)]
mod tests;
