//! The loop filter (RFC 6386, 15): the edges between macroblocks and between their blocks, evened
//! out where they aren't the picture's own.

use crate::simd::{self, EdgeLimits};

/// How a macroblock is filtered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Strength {
    /// The filter's level, 0 for no filter.
    pub(crate) level: u8,
    /// Whether the edges between its blocks are filtered too.
    pub(crate) inner: bool,
}

/// The limits an edge is filtered by (15.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Limits {
    /// The most the samples at the edge may differ, by the measure the filters take: between
    /// macroblocks, and between blocks.
    pub(crate) outer: u8,
    pub(crate) inner: u8,
    /// The most neighbouring samples on either side may.
    pub(crate) interior: u8,
    /// Past which the variance at the edge is high.
    pub(crate) variance: u8,
}

/// The limits of each level.
pub(crate) type Levels = [Limits; 64];

/// The limits of each level in a frame, a key frame or not, of this `sharpness`.
pub(crate) fn levels(sharpness: u8, key: bool) -> Levels {
    let mut level = 0;
    [(); 64].map(|()| {
        let mut interior = level;
        if sharpness > 0 {
            interior >>= if sharpness > 4 { 2 } else { 1 };
            interior = interior.min(9 - sharpness.min(8));
        }
        let interior = interior.max(1);
        let variance = match level {
            40.. => 2 + u8::from(!key),
            20.. => 1 + u8::from(!key),
            15.. => 1,
            _ => 0,
        };
        let limits = Limits {
            outer: (level + 2) * 2 + interior,
            inner: level * 2 + interior,
            interior,
            variance,
        };
        level += 1;
        limits
    })
}

/// A number held to a signed byte.
#[inline(always)]
fn held(v: i16) -> i16 {
    v.clamp(-128, 127)
}

/// A sample as a number around 0, and back.
#[inline(always)]
fn signed(v: u8) -> i16 {
    i16::from(v) - 128
}

#[inline(always)]
fn sample(v: i16) -> u8 {
    (held(v) + 128) as u8
}

/// Whether the samples `p1`, `p0`, `q0` and `q1` around an edge differ by no more than `limit`.
#[inline(always)]
fn close([p1, p0, q0, q1]: [u8; 4], limit: u8) -> bool {
    u16::from(p0.abs_diff(q0)) * 2 + u16::from(p1.abs_diff(q1)) / 2 <= u16::from(limit)
}

/// Brings the two samples at the edge closer, by the outer two as well if `outer`: the samples, and
/// by how much the one after the edge changed.
#[inline(always)]
fn adjust([p1, p0, q0, q1]: [u8; 4], outer: bool) -> ([u8; 2], i16) {
    let [p1, p0, q0, q1] = [p1, p0, q0, q1].map(signed);
    let a = held(if outer { held(p1 - q1) } else { 0 } + 3 * (q0 - p0));
    let (b, a) = (held(a + 3) >> 3, held(a + 4) >> 3);
    ([sample(p0 + b), sample(q0 - a)], a)
}

/// The simple filter (15.2) across one place of an edge.
#[inline(always)]
pub(crate) fn simple(line: [u8; 4], limit: u8) -> [u8; 4] {
    let [p1, _, _, q1] = line;
    if !close(line, limit) {
        return line;
    }
    let ([p0, q0], _) = adjust(line, true);
    [p1, p0, q0, q1]
}

/// The normal filter (15.3) across one place of an edge between macroblocks, or between blocks.
#[inline(always)]
pub(crate) fn normal(line: [u8; 8], k: &EdgeLimits) -> [u8; 8] {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = line;
    let steps = [(p3, p2), (p2, p1), (p1, p0), (q0, q1), (q1, q2), (q2, q3)];
    let even = steps.iter().all(|(a, b)| a.abs_diff(*b) <= k.interior);
    if !even || !close([p1, p0, q0, q1], k.limit) {
        return line;
    }
    let varied = p1.abs_diff(p0) > k.variance || q1.abs_diff(q0) > k.variance;
    if varied {
        let ([p0, q0], _) = adjust([p1, p0, q0, q1], true);
        return [p3, p2, p1, p0, q0, q1, q2, q3];
    }
    if !k.between_mbs {
        let ([new_p0, new_q0], a) = adjust([p1, p0, q0, q1], false);
        let a = (a + 1) >> 1;
        let (p1, q1) = (sample(signed(p1) + a), sample(signed(q1) - a));
        return [p3, p2, p1, new_p0, new_q0, q1, q2, q3];
    }
    let [s1, s0, t0, t1] = [p1, p0, q0, q1].map(signed);
    let w = held(held(s1 - t1) + 3 * (t0 - s0));
    let [a, b, c] = [27, 18, 9].map(|n| held((n * w + 63) >> 7));
    [
        p3,
        sample(signed(p2) + c),
        sample(s1 + b),
        sample(s0 + a),
        sample(t0 - a),
        sample(t1 - b),
        sample(signed(q2) - c),
        q3,
    ]
}

/// The planes of a frame's lines around the row of macroblocks being filtered: each with where the
/// row starts in it and its stride.
pub(crate) type Planes<'a> = [(&'a mut [u8], usize, usize); 3];

/// Filters a row of macroblocks, one strength each: `first` for the frame's topmost, which has no
/// edge above it.
pub(crate) fn row(
    planes: &mut Planes<'_>,
    strengths: &[Strength],
    (levels, simple): (&Levels, bool),
    first: bool,
) {
    for (column, s) in strengths.iter().enumerate() {
        let Some(k) = levels.get(usize::from(s.level)).filter(|_| s.level > 0) else {
            continue;
        };
        // The macroblock's own edge and those within it: upright ones first, then level ones.
        let outer = [column > 0, !first];
        if simple {
            simple_macroblock(planes, column, k, outer, s.inner);
        } else {
            macroblock(planes, column, k, outer, s.inner);
        }
    }
}

/// Filters a macroblock's edges in the luma by the simple filter: its left and upper ones if `outer`
/// says so, and those between its blocks if `inner`.
fn simple_macroblock(
    [(plane, base, stride), ..]: &mut Planes<'_>,
    column: usize,
    k: &Limits,
    [left, top]: [bool; 2],
    inner: bool,
) {
    let (at, stride) = (*base + column * 16, *stride);
    if left {
        simd::simple_upright(plane, at, stride, k.outer);
    }
    if inner {
        for x in [4, 8, 12] {
            simd::simple_upright(plane, at + x, stride, k.inner);
        }
    }
    if top {
        simd::simple_level(plane, at, stride, k.outer);
    }
    if inner {
        for y in [4, 8, 12] {
            simd::simple_level(plane, at + y * stride, stride, k.inner);
        }
    }
}

/// The same by the normal filter, in all three planes.
fn macroblock(
    [
        (luma, base, stride),
        (u, chroma_base, chroma_stride),
        (v, ..),
    ]: &mut Planes<'_>,
    column: usize,
    k: &Limits,
    [left, top]: [bool; 2],
    inner: bool,
) {
    let (at, stride) = (*base + column * 16, *stride);
    let (chroma_at, chroma_stride) = (*chroma_base + column * 8, *chroma_stride);
    let (outer_k, inner_k) = (EdgeLimits::new(k, true), EdgeLimits::new(k, false));
    if left {
        simd::upright_16(luma, at, stride, &outer_k);
        simd::upright_8([&mut **u, &mut **v], chroma_at, chroma_stride, &outer_k);
    }
    if inner {
        for x in [4, 8, 12] {
            simd::upright_16(luma, at + x, stride, &inner_k);
        }
        simd::upright_8([&mut **u, &mut **v], chroma_at + 4, chroma_stride, &inner_k);
    }
    if top {
        simd::level_16(luma, at, stride, &outer_k);
        simd::level_8([&mut **u, &mut **v], chroma_at, chroma_stride, &outer_k);
    }
    if inner {
        for y in [4, 8, 12] {
            simd::level_16(luma, at + y * stride, stride, &inner_k);
        }
        let chroma_at = chroma_at + 4 * chroma_stride;
        simd::level_8([&mut **u, &mut **v], chroma_at, chroma_stride, &inner_k);
    }
}

/// The normal filter at `count` places of an edge of `plane`, the first of them before the sample at
/// `at`: the samples around the edge are `across` apart, and the places `along`.
pub(crate) fn edge(
    plane: &mut [u8],
    at: usize,
    (across, along): (usize, usize),
    count: usize,
    k: &EdgeLimits,
) {
    for i in 0..count {
        filter_place::<8>(plane, at + i * along, across, |line| normal(line, k));
    }
}

/// The simple filter at sixteen places of an edge.
pub(crate) fn simple_edge(plane: &mut [u8], at: usize, (across, along): (usize, usize), limit: u8) {
    for i in 0..16 {
        filter_place::<4>(plane, at + i * along, across, |line| simple(line, limit));
    }
}

/// Filters the `N` samples of `plane` around the edge before the one at `at`, `across` apart.
#[inline(always)]
fn filter_place<const N: usize>(
    plane: &mut [u8],
    at: usize,
    across: usize,
    filter: impl FnOnce([u8; N]) -> [u8; N],
) {
    let Some(from) = at.checked_sub(N / 2 * across) else {
        return;
    };
    let mut line = [0; N];
    for (i, v) in line.iter_mut().enumerate() {
        *v = plane.get(from + i * across).copied().unwrap_or(0);
    }
    for (i, v) in filter(line).into_iter().enumerate() {
        if let Some(to) = plane.get_mut(from + i * across) {
            *to = v;
        }
    }
}

#[cfg(test)]
mod tests;
