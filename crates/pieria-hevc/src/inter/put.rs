//! Weighted sample prediction (ITU-T H.265, 8.5.3.3.4): one or two 14-bit predictions turned
//! into samples, by default or with a slice's weights.

use crate::plane::{Sample, lines_mut};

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
    let round = 1 << (shift - 1);
    for (to, p) in lines_mut(to.data, to.at, to.stride, w).zip(p.chunks_exact(w)) {
        for (s, &p) in to.iter_mut().zip(p) {
            *s = S::from_short((p.saturating_add(round) >> shift).clamp(0, most));
        }
    }
}

/// Writes the mean of the predictions `p` and `q` (8-263).
pub(crate) fn mean<S: Sample>(to: Target<'_, S>, p: &[i16], q: &[i16], w: usize, bit_depth: u32) {
    let (shift, most) = (15 - bit_depth, (1 << bit_depth) - 1);
    let round = 1 << (shift - 1);
    let from = p.chunks_exact(w).zip(q.chunks_exact(w));
    for (to, (p, q)) in lines_mut(to.data, to.at, to.stride, w).zip(from) {
        for (s, (&p, &q)) in to.iter_mut().zip(p.iter().zip(q)) {
            let sum = p.saturating_add(q).saturating_add(round);
            *s = S::from_short((sum >> shift).clamp(0, most));
        }
    }
}

/// Writes the prediction `p` with its weight and offset (8-265).
pub(crate) fn weighted<S: Sample>(
    to: Target<'_, S>,
    p: &[i16],
    w: usize,
    bit_depth: u32,
    log2: u32,
    (weight, offset): (i32, i32),
) {
    let most = (1 << bit_depth) - 1;
    let round = 1 << (log2 - 1);
    for (to, p) in lines_mut(to.data, to.at, to.stride, w).zip(p.chunks_exact(w)) {
        for (s, &p) in to.iter_mut().zip(p) {
            let v = ((i32::from(p) * weight + round) >> log2) + offset;
            *s = S::new(v.clamp(0, most));
        }
    }
}

/// Writes the predictions `p` and `q` with their weights and offsets (8-266).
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
    let round = (o0 + o1 + 1) << e.log2;
    let from = p.chunks_exact(w).zip(q.chunks_exact(w));
    for (to, (p, q)) in lines_mut(to.data, to.at, to.stride, w).zip(from) {
        for (s, (&p, &q)) in to.iter_mut().zip(p.iter().zip(q)) {
            let v = (i32::from(p) * w0 + i32::from(q) * w1 + round) >> (e.log2 + 1);
            *s = S::new(v.clamp(0, most));
        }
    }
}
