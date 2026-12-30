//! The kernels of the loop filters, written once over the instructions [`ops`](super::ops) names.

use super::EdgeLimits;
use super::ops::*;
use super::window::Window;

/// Whether the samples around an edge are filtered: all ones where they are.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn close([p1, p0, q0, q1]: [V; 4], limit: u8) -> V {
    let step = apart(p0, q0);
    let sum = plus_capped(plus_capped(step, step), halved(apart(p1, q1)));
    at_most(sum, splat(limit))
}

/// `base` and three times the difference of `q0` and `p0`, held to a signed byte.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn leaned(base: V, p0: V, q0: V) -> V {
    // Held after each addition, which gives the same: the three go the same way.
    let step = signed_minus(q0, p0);
    signed_plus(signed_plus(signed_plus(base, step), step), step)
}

/// The two samples at an edge brought closer by `a`, and by how much the one after it changed.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn closer(p0: V, q0: V, a: V) -> [V; 3] {
    let down = signed_eighth(signed_plus(a, splat(4)));
    let up = signed_eighth(signed_plus(a, splat(3)));
    [signed_plus(p0, up), signed_minus(q0, down), down]
}

/// The simple filter across sixteen places of an edge, or nothing where it changes none.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn simple([p1, p0, q0, q1]: [V; 4], limit: u8) -> Option<[V; 2]> {
    let mask = close([p1, p0, q0, q1], limit);
    if !any(mask) {
        return None;
    }
    let (p1, p0, q0, q1) = (turned(p1), turned(p0), turned(q0), turned(q1));
    let a = and(leaned(signed_minus(p1, q1), p0, q0), mask);
    let [p0, q0, _] = closer(p0, q0, a);
    Some([turned(p0), turned(q0)])
}

/// The normal filter across sixteen places of an edge, or nothing where it changes none.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn normal([p3, p2, p1, p0, q0, q1, q2, q3]: [V; 8], k: &EdgeLimits) -> Option<[V; 8]> {
    let inner = most(apart(p1, p0), apart(q1, q0));
    let outer = most(
        most(apart(p3, p2), apart(p2, p1)),
        most(apart(q3, q2), apart(q2, q1)),
    );
    let even = at_most(most(inner, outer), splat(k.interior));
    let mask = and(even, close([p1, p0, q0, q1], k.limit));
    if !any(mask) {
        return None;
    }
    let calm = at_most(inner, splat(k.variance));
    let (s1, s0, t0, t1) = (turned(p1), turned(p0), turned(q0), turned(q1));
    let ends = signed_minus(s1, t1);
    if !k.between_mbs {
        // The outer two count only where the variance is high, and change only where it isn't.
        let a = and(leaned(without(ends, calm), s0, t0), mask);
        let [s0, t0, a] = closer(s0, t0, a);
        let a = and(signed_half_up(a), calm);
        let (s1, t1) = (signed_plus(s1, a), signed_minus(t1, a));
        return Some([
            p3,
            p2,
            turned(s1),
            turned(s0),
            turned(t0),
            turned(t1),
            q2,
            q3,
        ]);
    }
    let w = and(leaned(ends, s0, t0), mask);
    let [s0, t0, _] = closer(s0, t0, without(w, calm));
    // Where the variance isn't high, 27, 18 and 9 128ths of the change, the nearer the more.
    let [low, high] = widened(and(w, calm));
    let (low, high) = (times(low, 9), times(high, 9));
    let (l, h) = (plus(low, words(63)), plus(high, words(63)));
    let c = narrowed([shifted_7(l), shifted_7(h)]);
    let (l, h) = (plus(l, low), plus(h, high));
    let b = narrowed([shifted_7(l), shifted_7(h)]);
    let a = narrowed([shifted_7(plus(l, low)), shifted_7(plus(h, high))]);
    Some([
        p3,
        turned(signed_plus(turned(p2), c)),
        turned(signed_plus(s1, b)),
        turned(signed_plus(s0, a)),
        turned(signed_minus(t0, a)),
        turned(signed_minus(t1, b)),
        turned(signed_minus(turned(q2), c)),
        q3,
    ])
}

/// The vectors of the first half by turns with those of the second. Of eight rows of two parts, eight
/// bytes each, four rounds make the eight columns, a place of one part after its like of the other;
/// three more give the rows back.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn shuffled([a, b, c, d, e, f, g, h]: [V; 8]) -> [V; 8] {
    let [r0, r1] = mixed(a, e);
    let [r2, r3] = mixed(b, f);
    let [r4, r5] = mixed(c, g);
    let [r6, r7] = mixed(d, h);
    [r0, r1, r2, r3, r4, r5, r6, r7]
}

/// The eight columns around an upright edge: eight lines of each of two parts.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn columns(a: &Window<&mut [u8], 8>, b: &Window<&mut [u8], 8>) -> [V; 8] {
    let mut rows = [splat(0); 8];
    for (i, row) in rows.iter_mut().enumerate() {
        *row = load_two(a.part(i, 0), b.part(i, 0));
    }
    shuffled(shuffled(shuffled(shuffled(rows))))
}

/// Writes the middle four of [`columns`] back.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn put_middle([a, b]: &mut [Window<&mut [u8], 8>; 2], [p1, p0, q0, q1]: [V; 4]) {
    let [left, left_high] = mixed(p1, p0);
    let [right, right_high] = mixed(q0, q1);
    let [r0, r1] = mixed_pairs(left, right);
    let [r2, r3] = mixed_pairs(left_high, right_high);
    for (i, v) in [r0, r1, r2, r3].into_iter().enumerate() {
        // The places of the two parts are by turns.
        let [a0, b0, a1, b1] = fours(v);
        a.put(2 * i, 2, a0);
        b.put(2 * i, 2, b0);
        a.put(2 * i + 1, 2, a1);
        b.put(2 * i + 1, 2, b1);
    }
}

/// The eight lines of each of two `parts` around the upright edge at `ats`.
#[inline(always)]
fn around(
    [a, b]: [&mut [u8]; 2],
    [at_a, at_b]: [usize; 2],
    stride: usize,
) -> Option<[Window<&mut [u8], 8>; 2]> {
    let a = Window::new(a, at_a.wrapping_sub(4), stride, 8)?;
    let b = Window::new(b, at_b.wrapping_sub(4), stride, 8)?;
    Some([a, b])
}

/// The normal filter along an upright edge, eight lines in each of two `parts`, `ats` being the first
/// sample after the edge in each.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn upright(parts: [&mut [u8]; 2], ats: [usize; 2], stride: usize, k: &EdgeLimits) {
    let Some(mut parts) = around(parts, ats, stride) else {
        return;
    };
    let [a, b] = &mut parts;
    let Some(changed) = normal(columns(a, b), k) else {
        return;
    };
    if k.between_mbs {
        let rows = shuffled(shuffled(shuffled(changed)));
        for (i, v) in rows.into_iter().enumerate() {
            a.put(i, 0, bytes8(v));
            b.put(i, 0, bytes8_high(v));
        }
    } else {
        let [_, _, p1, p0, q0, q1, _, _] = changed;
        put_middle(&mut parts, [p1, p0, q0, q1]);
    }
}

/// The same for the simple filter.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn simple_upright(parts: [&mut [u8]; 2], ats: [usize; 2], stride: usize, limit: u8) {
    let Some(mut parts) = around(parts, ats, stride) else {
        return;
    };
    let [a, b] = &parts;
    let [_, _, p1, p0, q0, q1, _, _] = columns(a, b);
    if let Some([p0, q0]) = simple([p1, p0, q0, q1], limit) {
        put_middle(&mut parts, [p1, p0, q0, q1]);
    }
}

/// The simple filter along a level edge.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn simple_level(plane: &mut [u8], at: usize, stride: usize, limit: u8) {
    let window = Window::<_, 16>::new(plane, at.wrapping_sub(2 * stride), stride, 4);
    let Some(mut window) = window else { return };
    let four = [
        load(window.row(0)),
        load(window.row(1)),
        load(window.row(2)),
        load(window.row(3)),
    ];
    if let Some([p0, q0]) = simple(four, limit) {
        window.put(1, 0, bytes16(p0));
        window.put(2, 0, bytes16(q0));
    }
}

/// The normal filter along a level edge of the luma, 16 samples long.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn level_16(plane: &mut [u8], at: usize, stride: usize, k: &EdgeLimits) {
    let window = Window::<_, 16>::new(plane, at.wrapping_sub(4 * stride), stride, 8);
    let Some(mut window) = window else { return };
    let mut eight = [splat(0); 8];
    for (i, v) in eight.iter_mut().enumerate() {
        *v = load(window.row(i));
    }
    let Some([_, p2, p1, p0, q0, q1, q2, _]) = normal(eight, k) else {
        return;
    };
    window.put(2, 0, bytes16(p1));
    window.put(3, 0, bytes16(p0));
    window.put(4, 0, bytes16(q0));
    window.put(5, 0, bytes16(q1));
    if k.between_mbs {
        window.put(1, 0, bytes16(p2));
        window.put(6, 0, bytes16(q2));
    }
}

/// The same for the chroma, 8 samples of each plane.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn level_8(planes: [&mut [u8]; 2], at: usize, stride: usize, k: &EdgeLimits) {
    let from = at.wrapping_sub(4 * stride);
    let [a, b] = planes.map(|plane| Window::<_, 8>::new(plane, from, stride, 8));
    let (Some(mut a), Some(mut b)) = (a, b) else {
        return;
    };
    let mut eight = [splat(0); 8];
    for (i, v) in eight.iter_mut().enumerate() {
        *v = load_two(a.row(i), b.row(i));
    }
    let Some(changed) = normal(eight, k) else {
        return;
    };
    for (i, v) in changed.into_iter().enumerate().skip(1).take(6) {
        a.put(i, 0, bytes8(v));
        b.put(i, 0, bytes8_high(v));
    }
}
