//! The deblocking filter on samples above 8 bits (8.7.2.2 to 8.7.2.4), where they lie: 8 lines of
//! an edge at a time, half a luma edge's or one component's of a chroma edge, every sum of
//! the filter in the 16 bits it fits (at most 16 samples of 10 bits). α, β and tC0 come in units
//! of 8 bits and are shifted up here.

use super::ops::{
    V, add, and, any, apart, high16, high32, high64, less, load, load_signed, load4, low16, low32,
    low64, max, mean, min, sar, select, shl, shr, splat, store, sub,
};
use crate::sample::{Deep, Sample};
use crate::simd::Edge;
use crate::simd::window::Window;

/// What 8 lines are filtered with.
#[derive(Clone, Copy)]
struct Half {
    alpha: V,
    beta: V,
    /// Below 0 in a lane that isn't filtered; not read where `strong`.
    tc0: V,
    /// `(α >> 2) + 2`, within which p0 and q0 lie for the strong filter to reach p1 and p2.
    close: V,
    strong: bool,
}

/// Half `h` of `e` for samples of `B` bits.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn half<const B: u32>(e: &Edge, h: usize) -> Half {
    let up = Deep::<B>::UP;
    let of = |both: [u8; 2]| u16::from(both.get(h).copied().unwrap_or(0)) << up;
    let tc0 = e.tc0.as_chunks::<8>().0.get(h).copied().unwrap_or([-1; 8]);
    let alpha = of(e.alpha);
    Half {
        alpha: splat(alpha),
        beta: splat(of(e.beta)),
        tc0: load_signed(&tc0.map(|t| i16::from(t) << up)),
        close: splat((alpha >> 2) + 2),
        strong: e.strong,
    }
}

/// `filterSamplesFlag` (8-468) of each lane.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn filtered([p1, p0, q0, q1]: [V; 4], t: &Half) -> V {
    let near = and(
        less(apart(p0, q0), t.alpha),
        and(less(apart(p1, p0), t.beta), less(apart(q1, q0), t.beta)),
    );
    if t.strong {
        near
    } else {
        and(near, less(splat(u16::MAX), t.tc0))
    }
}

/// `v` kept from `-t` to `t`.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn within(v: V, t: V) -> V {
    max(min(v, t), sub(splat(0), t))
}

/// p0 and q0 of the filter at bS below 4 (8-470 to 8-473, 8-477); `tc` is 0 in a lane that isn't
/// filtered, which keeps its samples.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn step<const B: u32>([p1, p0, q0, q1]: [V; 4], tc: V) -> [V; 2] {
    let sum = add(add(shl::<2>(sub(q0, p0)), sub(p1, q1)), splat(4));
    let delta = within(sar::<3>(sum), tc);
    let clip = |v| max(min(v, splat(Deep::<B>::MAX as u16)), splat(0));
    [clip(add(p0, delta)), clip(sub(q0, delta))]
}

/// p1 (or q1) of the filter at bS below 4 (8-479, 8-480), `avg` being the mean of p0 and q0,
/// moved by `t` at most: 0 in a lane that keeps its p1.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn toward(p2: V, p1: V, avg: V, t: V) -> V {
    let by = sar::<1>(sub(add(p2, avg), shl::<1>(p1)));
    add(p1, within(by, t))
}

/// `(2 p1 + p0 + q1 + 2) >> 2`: p0 of the strong filter where it doesn't reach p1 and p2, and
/// chroma's p0 at bS 4 (8-488).
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn weak_side(p1: V, p0: V, q1: V) -> V {
    shr::<2>(add(add(shl::<1>(p1), splat(2)), add(p0, q1)))
}

/// One side of the strong filter (8.7.2.4), p's as written (q's with the rows reversed): p0, p1
/// and p2 where `sp`, else p0 from p1, p0 and q1 and the rest kept.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn strong_side([p3, p2, p1, p0, q0, q1]: [V; 6], sp: V) -> [V; 3] {
    let four = splat(4);
    let sum = add(add(p1, p0), q0);
    let s0 = shr::<3>(add(add(p2, q1), add(shl::<1>(sum), four)));
    let s1 = shr::<2>(add(add(sum, p2), splat(2)));
    let outer = add(shl::<1>(add(p3, p2)), p2);
    let s2 = shr::<3>(add(add(outer, sum), four));
    [
        select(sp, s0, weak_side(p1, p0, q1)),
        select(sp, s1, p1),
        select(sp, s2, p2),
    ]
}

/// 8 lines of a luma edge filtered: p3 to q3 in, p2 to q2 out, or `None` where none is.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn luma<const B: u32>([p3, p2, p1, p0, q0, q1, q2, q3]: [V; 8], t: &Half) -> Option<[V; 6]> {
    let on = filtered([p1, p0, q0, q1], t);
    if !any(on) {
        return None;
    }
    let ap = and(less(apart(p2, p0), t.beta), on);
    let aq = and(less(apart(q2, q0), t.beta), on);
    if !t.strong {
        // tC = tC0 + ap + aq (8-469), the comparisons' all-ones being -1.
        let tc = and(sub(sub(t.tc0, ap), aq), on);
        let [n0, m0] = step::<B>([p1, p0, q0, q1], tc);
        let avg = mean(p0, q0);
        let n1 = toward(p2, p1, avg, and(t.tc0, ap));
        let m1 = toward(q2, q1, avg, and(t.tc0, aq));
        return Some([p2, n1, n0, m0, m1, q2]);
    }
    let close = less(apart(p0, q0), t.close);
    let [n0, n1, n2] = strong_side([p3, p2, p1, p0, q0, q1], and(ap, close));
    let [m0, m1, m2] = strong_side([q3, q2, q1, q0, p0, p1], and(aq, close));
    Some([
        select(on, n2, p2),
        select(on, n1, p1),
        select(on, n0, p0),
        select(on, m0, q0),
        select(on, m1, q1),
        select(on, m2, q2),
    ])
}

/// 8 lines of a chroma edge filtered: p1 to q1 in, p0 and q0 out, or `None` where none is.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn chroma<const B: u32>([p1, p0, q0, q1]: [V; 4], t: &Half) -> Option<[V; 2]> {
    let on = filtered([p1, p0, q0, q1], t);
    if !any(on) {
        return None;
    }
    if t.strong {
        let (n0, m0) = (weak_side(p1, p0, q1), weak_side(q1, q0, p1));
        return Some([select(on, n0, p0), select(on, m0, q0)]);
    }
    // tC = tC0 + 1 (8-470), 0 where the lane isn't filtered.
    let tc = and(add(t.tc0, splat(1)), on);
    Some(step::<B>([p1, p0, q0, q1], tc))
}

/// An 8x8 block of lanes with its rows as columns.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn transpose([a0, a1, a2, a3, a4, a5, a6, a7]: [V; 8]) -> [V; 8] {
    // Rows i and i + 4 by turns, three times over.
    let (b0, b1) = (low16(a0, a4), high16(a0, a4));
    let (b2, b3) = (low16(a1, a5), high16(a1, a5));
    let (b4, b5) = (low16(a2, a6), high16(a2, a6));
    let (b6, b7) = (low16(a3, a7), high16(a3, a7));
    let (c0, c1) = (low16(b0, b4), high16(b0, b4));
    let (c2, c3) = (low16(b1, b5), high16(b1, b5));
    let (c4, c5) = (low16(b2, b6), high16(b2, b6));
    let (c6, c7) = (low16(b3, b7), high16(b3, b7));
    [
        low16(c0, c4),
        high16(c0, c4),
        low16(c1, c5),
        high16(c1, c5),
        low16(c2, c6),
        high16(c2, c6),
        low16(c3, c7),
        high16(c3, c7),
    ]
}

/// 8 rows of 4 samples, each in a vector's low half, as 4 lanes of 8.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn columns([r0, r1, r2, r3, r4, r5, r6, r7]: [V; 8]) -> [V; 4] {
    let (a, b) = (low16(r0, r1), low16(r2, r3));
    let (c, d) = (low16(r4, r5), low16(r6, r7));
    let (top, bottom) = (low32(a, b), low32(c, d));
    let (top2, bottom2) = (high32(a, b), high32(c, d));
    [
        low64(top, bottom),
        high64(top, bottom),
        low64(top2, bottom2),
        high64(top2, bottom2),
    ]
}

/// [`Kernels::luma_across`](crate::sample::Kernels::luma_across) in vectors.
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
pub(super) fn luma_across<const B: u32>(
    plane: &mut [Deep<B>],
    first: usize,
    stride: usize,
    e: &Edge,
) -> bool {
    let Some(mut w) = Window::<8, 16, _>::new(plane, first, stride) else {
        return false;
    };
    let mut on = false;
    for h in 0..2 {
        let mut rows = [splat(0); 8];
        for (i, row) in rows.iter_mut().enumerate() {
            *row = load(&w.row(8 * h + i));
        }
        let lanes = transpose(rows);
        let Some([n2, n1, n0, m0, m1, m2]) = luma::<B>(lanes, &half::<B>(e, h)) else {
            continue;
        };
        on = true;
        let [p3, .., q3] = lanes;
        let rows = transpose([p3, n2, n1, n0, m0, m1, m2, q3]);
        for (i, row) in rows.into_iter().enumerate() {
            w.put(8 * h + i, 0, store::<B>(row));
        }
    }
    on
}

/// [`Kernels::luma_along`](crate::sample::Kernels::luma_along) in vectors.
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
pub(super) fn luma_along<const B: u32>(
    plane: &mut [Deep<B>],
    first: usize,
    stride: usize,
    e: &Edge,
) -> bool {
    let Some(mut w) = Window::<16, 8, _>::new(plane, first, stride) else {
        return false;
    };
    let mut on = false;
    for h in 0..2 {
        let mut rows = [splat(0); 8];
        for (k, row) in rows.iter_mut().enumerate() {
            if let Some(part) = w.row(k).as_chunks::<8>().0.get(h) {
                *row = load(part);
            }
        }
        let Some(new) = luma::<B>(rows, &half::<B>(e, h)) else {
            continue;
        };
        on = true;
        for (k, row) in new.into_iter().enumerate() {
            // Only the strong filter changes p2 and q2.
            if e.strong || (1..5).contains(&k) {
                w.put(k + 1, 8 * h, store::<B>(row));
            }
        }
    }
    on
}

/// [`Kernels::chroma_across`](crate::sample::Kernels::chroma_across) in vectors.
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
pub(super) fn chroma_across<const B: u32>(
    [cb, cr]: [&mut [Deep<B>]; 2],
    first: usize,
    stride: usize,
    e: &Edge,
) -> bool {
    let windows = (
        Window::<4, 8, _>::new(cb, first, stride),
        Window::<4, 8, _>::new(cr, first, stride),
    );
    let (Some(cb), Some(cr)) = windows else {
        return false;
    };
    let mut on = false;
    for (h, mut w) in [cb, cr].into_iter().enumerate() {
        let mut rows = [splat(0); 8];
        for (i, row) in rows.iter_mut().enumerate() {
            *row = load4(&w.row(i));
        }
        let Some([n0, m0]) = chroma::<B>(columns(rows), &half::<B>(e, h)) else {
            continue;
        };
        on = true;
        // Each line's p0 and q0 side by side.
        let (top, bottom) = (store::<B>(low16(n0, m0)), store::<B>(high16(n0, m0)));
        let pairs = top
            .as_chunks::<2>()
            .0
            .iter()
            .chain(bottom.as_chunks::<2>().0);
        for (i, pair) in pairs.enumerate() {
            w.put(i, 1, *pair);
        }
    }
    on
}

/// [`Kernels::chroma_along`](crate::sample::Kernels::chroma_along) in vectors.
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
pub(super) fn chroma_along<const B: u32>(
    [cb, cr]: [&mut [Deep<B>]; 2],
    first: usize,
    stride: usize,
    e: &Edge,
) -> bool {
    let windows = (
        Window::<8, 4, _>::new(cb, first, stride),
        Window::<8, 4, _>::new(cr, first, stride),
    );
    let (Some(cb), Some(cr)) = windows else {
        return false;
    };
    let mut on = false;
    for (h, mut w) in [cb, cr].into_iter().enumerate() {
        let mut rows = [splat(0); 4];
        for (k, row) in rows.iter_mut().enumerate() {
            *row = load(&w.row(k));
        }
        let Some([n0, m0]) = chroma::<B>(rows, &half::<B>(e, h)) else {
            continue;
        };
        on = true;
        w.put(1, 0, store::<B>(n0));
        w.put(2, 0, store::<B>(m0));
    }
    on
}
