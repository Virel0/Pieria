//! A predicted block written to a plane (ITU-T H.264, 8.4.2.3): one prediction as it is, the
//! mean of two, or either weighted, each case in a loop of its own.

use crate::simd;
use crate::weights::{self, Weight};

/// Whether weights `w` change nothing of the predictions of the lists `used`: weights of
/// `1 << log_wd` with no offsets, as implicit weights are for a B picture midway between its
/// references (32, 32). `(2^L a + 2^L b + 2^L) >> (L + 1)` is `(a + b + 1) >> 1`, and
/// `(2^L a + 2^(L - 1)) >> L` is `a`.
pub(super) fn plain(w: &Weight, used: (bool, bool)) -> bool {
    let unit = 1i32.checked_shl(w.log_wd);
    let [w0, w1] = w.w;
    let [o0, o1] = w.o;
    let (first, second) = (unit == Some(w0) && o0 == 0, unit == Some(w1) && o1 == 0);
    match used {
        (true, true) => first && second,
        (true, false) => first,
        (false, true) => second,
        (false, false) => false,
    }
}

/// Where a predicted block goes in a plane: its first sample, the distance between its lines,
/// and its size.
#[derive(Debug, Clone, Copy)]
pub(super) struct Area {
    pub(super) at: usize,
    pub(super) stride: usize,
    pub(super) w: usize,
    pub(super) h: usize,
}

/// Writes the block's samples from predictions `p` of the lists `used`, whose rows are `P`
/// apart, weighted by `wt` where the weights change anything ([`plain`]): by the block's
/// width, each case in a loop of its own over rows whose size the compiler knows.
pub(super) fn put<const P: usize>(
    plane: &mut [u8],
    a: Area,
    p: (&[u8], &[u8]),
    used: (bool, bool),
    wt: Option<&Weight>,
) {
    match a.w {
        16 => put_w::<16, P>(plane, a, p, used, wt),
        8 => put_w::<8, P>(plane, a, p, used, wt),
        4 => put_w::<4, P>(plane, a, p, used, wt),
        _ => put_w::<2, P>(plane, a, p, used, wt),
    }
}

/// Whether anything is left to write of a block predicted from the lists `used`, after the
/// predictions `done` went straight to the plane: not where each list used did.
#[inline]
pub(super) fn left(used: (bool, bool), done: (bool, bool)) -> bool {
    !matches!(
        (used, done),
        ((true, true), (true, true)) | ((true, false), (true, _)) | ((false, true), (_, true))
    )
}

/// Writes what is left to write of a block predicted from the lists `used`: nothing for a
/// list whose prediction went straight to the plane (`done`), the second prediction averaged
/// over the first where only the first did, and otherwise the block as [`put`] writes it.
pub(super) fn finish<const P: usize>(
    plane: &mut [u8],
    a: Area,
    p: (&[u8], &[u8]),
    used: (bool, bool),
    (wt, done): (Option<&Weight>, (bool, bool)),
) {
    match (used, done) {
        _ if !left(used, done) => {}
        ((true, true), (true, false)) => match a.w {
            16 => simd::blend::<16, P>(plane, a.at, a.stride, p.1),
            8 => simd::blend::<8, P>(plane, a.at, a.stride, p.1),
            4 => simd::blend::<4, P>(plane, a.at, a.stride, p.1),
            _ => simd::blend::<2, P>(plane, a.at, a.stride, p.1),
        },
        _ => put::<P>(plane, a, p, used, wt),
    }
}

/// [`put`] for a block `W` samples wide.
#[inline(always)]
fn put_w<const W: usize, const P: usize>(
    plane: &mut [u8],
    a: Area,
    p: (&[u8], &[u8]),
    used: (bool, bool),
    wt: Option<&Weight>,
) {
    // A square block with no weights is written through a window of the plane, its rows
    // checked once ([`simd::put`]); the others a row at a time.
    if wt.is_none() && a.h == W {
        return match used {
            (true, true) => simd::put_mean::<W, P>(plane, a.at, a.stride, p),
            (false, true) => simd::put::<W, P>(plane, a.at, a.stride, p.1),
            _ => simd::put::<W, P>(plane, a.at, a.stride, p.0),
        };
    }
    // A square block with weights the syntax can give is weighted in vector registers.
    let mix = match (used, wt) {
        _ if a.h != W => None,
        ((true, true), Some(w)) => simd::Mix::two(w),
        ((true, false), Some(w)) => simd::Mix::one(w, 0),
        ((false, true), Some(w)) => simd::Mix::one(w, 1),
        _ => None,
    };
    if let Some(m) = mix {
        return simd::put_mixed::<W, P>(plane, a.at, a.stride, p, &m);
    }
    match (used, wt) {
        ((true, true), None) => each_row::<W, P>(plane, a, p, |dst, s0, s1| {
            for ((o, &x), &z) in dst.iter_mut().zip(s0).zip(s1) {
                *o = ((u16::from(x) + u16::from(z) + 1) >> 1) as u8;
            }
        }),
        ((true, true), Some(w)) => each_row::<W, P>(plane, a, p, |dst, s0, s1| {
            for ((o, &x), &z) in dst.iter_mut().zip(s0).zip(s1) {
                *o = weights::two(x, z, w);
            }
        }),
        ((true, false), Some(w)) => each_row::<W, P>(plane, a, p, |dst, s0, _| {
            for (o, &x) in dst.iter_mut().zip(s0) {
                *o = weights::one(x, w.w[0], w.o[0], w.log_wd);
            }
        }),
        ((false, true), Some(w)) => each_row::<W, P>(plane, a, p, |dst, _, s1| {
            for (o, &x) in dst.iter_mut().zip(s1) {
                *o = weights::one(x, w.w[1], w.o[1], w.log_wd);
            }
        }),
        ((false, true), None) => each_row::<W, P>(plane, a, p, |dst, _, s1| *dst = *s1),
        _ => each_row::<W, P>(plane, a, p, |dst, s0, _| *dst = *s0),
    }
}

/// Runs `f` on each line of area `a` of `plane`, `W` samples wide, with the same line of each
/// list's prediction, whose rows are `P` apart. The predictions' rows are taken as arrays and
/// the plane's lines a stride at a time from what is left of it, so a line costs two
/// comparisons with a length; `f` is compiled into each caller, so a line's work is not a call
/// through a pointer.
#[inline(always)]
fn each_row<const W: usize, const P: usize>(
    plane: &mut [u8],
    a: Area,
    (p0, p1): (&[u8], &[u8]),
    f: impl Fn(&mut [u8; W], &[u8; W], &[u8; W]),
) {
    let (rows0, rows1) = (p0.as_chunks::<P>().0, p1.as_chunks::<P>().0);
    let mut rest = plane.get_mut(a.at..).unwrap_or_default();
    for (r0, r1) in rows0.iter().zip(rows1).take(a.h) {
        let from = std::mem::take(&mut rest);
        let (Some(dst), Some(s0), Some(s1)) = (
            from.first_chunk_mut::<W>(),
            r0.first_chunk::<W>(),
            r1.first_chunk::<W>(),
        ) else {
            return;
        };
        f(dst, s0, s1);
        rest = from.get_mut(a.stride..).unwrap_or_default();
    }
}
