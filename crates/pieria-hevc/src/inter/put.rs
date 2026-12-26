//! Weighted sample prediction (ITU-T H.265, 8.5.3.3.4): one or two 14-bit predictions turned
//! into samples, by default or with a slice's weights.

//!
//! A prediction filtered across and then down can reach 33,247, which 16 bits don't hold, and
//! wraps there. None is below -16,880, so taking [`MIDDLE`] off, wrapping again, gives each
//! exactly, as far from the middle of its range; what is worked out here adds it back.

use super::interp::{Source, strips};
use crate::plane::{Sample, lines_mut};

/// The middle of what 14-bit predictions reach.
pub(crate) const MIDDLE: i16 = 1 << 13;

/// The prediction the filters left in `p`, less [`MIDDLE`].
#[inline(always)]
fn centred(p: i16) -> i16 {
    p.wrapping_sub(MIDDLE)
}

/// How a component's predictions are weighted: `log2WD`, and the weight and the offset of
/// each list's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Explicit {
    pub(crate) log2: u32,
    pub(crate) lists: [(i32, i32); 2],
}

/// Where a block's samples go: the first at `at` of `data`, lines `stride` apart.
#[derive(Debug)]
pub(crate) struct Target<'a, S> {
    pub(crate) data: &'a mut [S],
    pub(crate) at: usize,
    pub(crate) stride: usize,
}

/// Writes the prediction `p`, `w` samples a line, rounded to `bit_depth` (8-262). A sum past
/// 16 bits saturates, here and in [`mean`], and is clipped all the same.
pub(crate) fn one<S: Sample>(to: Target<'_, S>, p: &[i16], w: usize, bit_depth: u32) {
    let (shift, most) = (14 - bit_depth, (1 << bit_depth) - 1);
    let round = MIDDLE + (1 << (shift - 1));
    for (to, p) in lines_mut(to.data, to.at, to.stride, w).zip(p.chunks_exact(w)) {
        for (s, &p) in to.iter_mut().zip(p) {
            let sum = centred(p).saturating_add(round);
            *s = S::from_short((sum >> shift).clamp(0, most));
        }
    }
}

/// Writes the mean of the predictions `p` and `q` (8-263).
pub(crate) fn mean<S: Sample>(to: Target<'_, S>, p: &[i16], q: &[i16], w: usize, bit_depth: u32) {
    let (shift, most) = (15 - bit_depth, (1 << bit_depth) - 1);
    let round = 2 * MIDDLE + (1 << (shift - 1));
    let from = p.chunks_exact(w).zip(q.chunks_exact(w));
    for (to, (p, q)) in lines_mut(to.data, to.at, to.stride, w).zip(from) {
        for (s, (&p, &q)) in to.iter_mut().zip(p.iter().zip(q)) {
            let sum = centred(p).saturating_add(centred(q)).saturating_add(round);
            *s = S::from_short((sum >> shift).clamp(0, most));
        }
    }
}

/// Writes the mean of the `w` by `h` samples of `p` and `q`: what [`mean`] makes of them as
/// predictions of 14 bits.
pub(crate) fn of_samples<S: Sample>(
    to: Target<'_, S>,
    [p, q]: [Source<'_, S>; 2],
    [w, h]: [usize; 2],
) {
    let strides = [p.stride, q.stride];
    strips!(w, x, L => {
        let mut out = to.data.get_mut(to.at + x..).unwrap_or_default();
        let (mut a, mut b) = (p.from(0, x), q.from(0, x));
        for _ in 0..h {
            let (Some(line), Some(p), Some(q)) =
                (out.first_chunk_mut::<L>(), a.first_chunk::<L>(), b.first_chunk::<L>())
            else {
                break;
            };
            *line = std::array::from_fn(|i| {
                let [p, q] = [p, q].map(|v| v.get(i).map_or(0, |s| s.short()));
                S::from_short((p + q + 1) >> 1)
            });
            out = out.get_mut(to.stride..).unwrap_or_default();
            a = a.get(strides[0]..).unwrap_or_default();
            b = b.get(strides[1]..).unwrap_or_default();
        }
    });
}

/// Writes the prediction `p` with its weight and offset (8-265). The twin of
/// [`crate::simd::put_weighted`].
pub(crate) fn weighted<S: Sample>(
    to: Target<'_, S>,
    p: &[i16],
    w: usize,
    bit_depth: u32,
    log2: u32,
    (weight, offset): (i32, i32),
) {
    let most = (1 << bit_depth) - 1;
    let round = i32::from(MIDDLE) * weight + (1 << (log2 - 1));
    for (to, p) in lines_mut(to.data, to.at, to.stride, w).zip(p.chunks_exact(w)) {
        for (s, &p) in to.iter_mut().zip(p) {
            let v = ((i32::from(centred(p)) * weight + round) >> log2) + offset;
            *s = S::new(v.clamp(0, most));
        }
    }
}

/// Writes the predictions `p` and `q` with their weights and offsets (8-266). The twin of
/// [`crate::simd::put_weighted_mean`].
pub(crate) fn weighted_mean<S: Sample>(
    to: Target<'_, S>,
    p: &[i16],
    q: &[i16],
    w: usize,
    bit_depth: u32,
    e: Explicit,
) {
    let most = (1 << bit_depth) - 1;
    let [(w0, o0), (w1, o1)] = e.lists;
    let round = i32::from(MIDDLE) * (w0 + w1) + ((o0 + o1 + 1) << e.log2);
    let from = p.chunks_exact(w).zip(q.chunks_exact(w));
    for (to, (p, q)) in lines_mut(to.data, to.at, to.stride, w).zip(from) {
        for (s, (&p, &q)) in to.iter_mut().zip(p.iter().zip(q)) {
            let v =
                (i32::from(centred(p)) * w0 + i32::from(centred(q)) * w1 + round) >> (e.log2 + 1);
            *s = S::new(v.clamp(0, most));
        }
    }
}
