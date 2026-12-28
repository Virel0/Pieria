//! The sample filtering process (8.8.5) on eight lines across an edge at once: each value a
//! lane of eight numbers, one for each line, and each choice the specification makes for a
//! line a mask over the lanes. The lanes are vector registers where the processor has them
//! and arrays otherwise ([`Lanes`]). [`super::lines`] words the same process a line at a
//! time, and the tests compare them.
//!
//! The numbers are of 16 bits at every bit depth: a sample of 12 bits and its differences
//! fit with their signs, and the sum of the sixteen samples of the widest filter fits
//! without one, so that sum is shifted as an unsigned number.

use super::bytes::{Filtered, eight};
use super::lines::Strength;
use crate::simd::Lanes;
use crate::simd::window::Window;

/// How many lines are filtered at once.
#[cfg(any(test, feature = "twins"))]
pub(crate) const LINES: usize = 8;

/// The narrow filter process (8.8.5.2): `p1`, `p0`, `q0` and `q1` filtered.
#[inline(always)]
fn narrow<V: Lanes>(has: V::Has, [p1, p0, q0, q1]: [V; 4], hev: V, bit_depth: u32) -> [V; 4] {
    let splat = |x: i32| V::splat(has, x as i16);
    let half = 1 << (bit_depth - 1);
    let (low, high, bias) = (
        splat(-half),
        splat(half - 1),
        splat(0x80 << (bit_depth - 8)),
    );
    let clamp = |x: V| x.larger(low).smaller(high);
    let (ps1, ps0, qs0, qs1) = (
        p1.minus(bias),
        p0.minus(bias),
        q0.minus(bias),
        q1.minus(bias),
    );
    let filter = clamp(ps1.minus(qs1)).and(hev);
    let step = qs0.minus(ps0);
    let filter = clamp(filter.plus(step).plus(step).plus(step));
    let filter1 = clamp(filter.plus(splat(4))).shr(3);
    let filter2 = clamp(filter.plus(splat(3))).shr(3);
    let oq0 = clamp(qs0.minus(filter1)).plus(bias);
    let op0 = clamp(ps0.plus(filter2)).plus(bias);
    let outer = filter1.plus(splat(1)).shr(1);
    let oq1 = q1.pick(hev, clamp(qs1.minus(outer)).plus(bias));
    let op1 = p1.pick(hev, clamp(ps1.plus(outer)).plus(bias));
    [op1, op0, oq0, oq1]
}

/// The sum of the taps around a sample from that around the one before: two samples taken, two
/// dropped.
#[inline(always)]
fn moved<V: Lanes>(sum: V, [a, b]: [V; 2], [c, d]: [V; 2]) -> V {
    sum.plus(a.minus(c)).plus(b.minus(d))
}

/// The wide filter process (8.8.5.3) with three samples each side of the middle one: `p2`
/// to `q2` from `p3` to `q3`.
#[inline(always)]
fn wide8<V: Lanes>(has: V::Has, [p3, p2, p1, p0, q0, q1, q2, q3]: [V; 8]) -> [V; 6] {
    let ends = p3.plus(p3).plus(p3).plus(p2);
    let near = p2.plus(p1).plus(p0).plus(q0);
    let a = ends.plus(near).plus(V::splat(has, 4));
    let b = moved(a, [p1, q1], [p3, p2]);
    let c = moved(b, [p0, q2], [p3, p1]);
    let d = moved(c, [q0, q3], [p3, p0]);
    let e = moved(d, [q1, q3], [p2, q0]);
    let f = moved(e, [q2, q3], [p1, q1]);
    [a, b, c, d, e, f].map(|sum| sum.shr_unsigned(3))
}

/// The wide filter process with seven samples each side of the middle one: `p6` to `q6`
/// from `p7` to `q7`, each as `old` has it where `rough` is all ones.
#[inline(always)]
fn wide16<V: Lanes>(has: V::Has, v: &[V; 16], rough: V, old: &[V; 16]) -> [V; 16] {
    let [
        p7,
        p6,
        p5,
        p4,
        p3,
        p2,
        p1,
        p0,
        q0,
        q1,
        q2,
        q3,
        q4,
        q5,
        q6,
        q7,
    ] = *v;
    let two = p7.plus(p7);
    let ends = two.plus(two).plus(two).plus(p7).plus(p6).plus(p6);
    let near = p5.plus(p4).plus(p3).plus(p2).plus(p1).plus(p0).plus(q0);
    let mut sum = ends.plus(near).plus(V::splat(has, 8));
    let mut out = *old;
    let new = |sum: V, old: V| old.pick(rough, sum.shr_unsigned(4));
    out[1] = new(sum, out[1]);
    sum = moved(sum, [p5, q1], [p7, p6]);
    out[2] = new(sum, out[2]);
    sum = moved(sum, [p4, q2], [p7, p5]);
    out[3] = new(sum, out[3]);
    sum = moved(sum, [p3, q3], [p7, p4]);
    out[4] = new(sum, out[4]);
    sum = moved(sum, [p2, q4], [p7, p3]);
    out[5] = new(sum, out[5]);
    sum = moved(sum, [p1, q5], [p7, p2]);
    out[6] = new(sum, out[6]);
    sum = moved(sum, [p0, q6], [p7, p1]);
    out[7] = new(sum, out[7]);
    sum = moved(sum, [q0, q7], [p7, p0]);
    out[8] = new(sum, out[8]);
    sum = moved(sum, [q1, q7], [p6, q0]);
    out[9] = new(sum, out[9]);
    sum = moved(sum, [q2, q7], [p5, q1]);
    out[10] = new(sum, out[10]);
    sum = moved(sum, [q3, q7], [p4, q2]);
    out[11] = new(sum, out[11]);
    sum = moved(sum, [q4, q7], [p3, q3]);
    out[12] = new(sum, out[12]);
    sum = moved(sum, [q5, q7], [p2, q4]);
    out[13] = new(sum, out[13]);
    sum = moved(sum, [q6, q7], [p1, q5]);
    out[14] = new(sum, out[14]);
    out
}

/// Filters across an edge on eight lines, whose four samples on each side are `v`, with filters
/// that reach `REACH` at most ([`Side::reach`](super::bytes::Side)). `far` gives the four samples
/// next to those on each side, `p7` to `p4` and `q4` to `q7`, if they are needed.
#[inline(always)]
fn across<V: Lanes, const REACH: u8>(
    has: V::Has,
    v: [V; 8],
    k: Strength,
    far: impl FnOnce() -> [V; 8],
) -> Filtered<V> {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = v;
    let scaled = |x: i32| V::splat(has, (x << (k.bit_depth - 8)) as i16);
    // The masks of the filter mask process (8.8.5.1), all ones where a line's edge isn't
    // filtered, has high variance, or isn't flat over four or eight samples each side.
    let near = p1.apart(p0).larger(q1.apart(q0));
    let steps = p3.apart(p2).larger(p2.apart(p1)).larger(near);
    let steps = steps.larger(q2.apart(q1)).larger(q3.apart(q2));
    let edge = p0.apart(q0);
    let edge = edge.plus(edge).plus(p1.apart(q1).shr(1));
    let outside = steps.above(scaled(k.limit));
    let outside = outside.or(edge.above(scaled(k.blimit)));
    if outside.all() {
        return Filtered::Same;
    }
    let hev = near.above(scaled(k.thresh));
    let inner = [p1, p0, q0, q1];
    let kept = |new: [V; 4]| {
        [
            p1.pick(outside, new[0]),
            p0.pick(outside, new[1]),
            q0.pick(outside, new[2]),
            q1.pick(outside, new[3]),
        ]
    };
    if REACH == 1 {
        return Filtered::Two(kept(narrow(has, inner, hev, k.bit_depth)));
    }
    let past = p2.apart(p0).larger(q2.apart(q0)).larger(near);
    let past = past.larger(p3.apart(p0)).larger(q3.apart(q0));
    let rough = past.above(scaled(1)).or(outside);
    let [e, f, g, h] = if rough.any() {
        kept(narrow(has, inner, hev, k.bit_depth))
    } else {
        inner
    };
    if rough.all() {
        return Filtered::Two([e, f, g, h]);
    }
    let [a, b, c, d, i, j] = wide8(has, v);
    let old = [
        p3,
        p2.pick(rough, a),
        e.pick(rough, b),
        f.pick(rough, c),
        g.pick(rough, d),
        h.pick(rough, i),
        q2.pick(rough, j),
        q3,
    ];
    if REACH == 2 {
        return Filtered::Three(old);
    }
    let [p7, p6, p5, p4, q4, q5, q6, q7] = far();
    let past = p7.apart(p0).larger(p6.apart(p0)).larger(p5.apart(p0));
    let past = past.larger(p4.apart(p0)).larger(q4.apart(q0));
    let past = past.larger(q5.apart(q0)).larger(q6.apart(q0));
    let rough = past.larger(q7.apart(q0)).above(scaled(1)).or(rough);
    if rough.all() {
        return Filtered::Three(old);
    }
    let all = [
        p7, p6, p5, p4, p3, p2, p1, p0, q0, q1, q2, q3, q4, q5, q6, q7,
    ];
    let [a, b, c, d, e, f, g, h] = old;
    let old = [p7, p6, p5, p4, a, b, c, d, e, f, g, h, q4, q5, q6, q7];
    Filtered::Seven(wide16(has, &all, rough, &old))
}

/// Filters the eight samples each side of an edge on eight lines (`v[ 7 ]` is `p0`,
/// `v[ 8 ]` is `q0`), with a filter of `size` at most (0 for 4 samples, 1 for 8, 2 for 16).
#[cfg(any(test, feature = "twins"))]
pub(crate) fn filter<V: Lanes>(has: V::Has, v: &mut [V; 16], size: u8, k: Strength) {
    let [a, b, c, d, near @ .., e, f, g, h] = *v;
    let far = || [a, b, c, d, e, f, g, h];
    let filtered = match size {
        0 => across::<V, 1>(has, near, k, far),
        1 => across::<V, 2>(has, near, k, far),
        _ => across::<V, 3>(has, near, k, far),
    };
    let mut put = |from: usize, new: &[V]| {
        for (slot, &new) in v.iter_mut().skip(from).zip(new) {
            *slot = new;
        }
    };
    match filtered {
        Filtered::Same => {}
        Filtered::Two(new) => put(6, &new),
        Filtered::Three(new) => put(4, &new),
        Filtered::Seven(new) => put(0, &new),
    }
}

/// Filters across an edge along a row, eight places from `place`, where the first `q0` is.
#[inline(always)]
pub(super) fn along<V: Lanes, const REACH: u8>(
    has: V::Has,
    (data, stride): (&mut [u16], usize),
    place: usize,
    k: Strength,
) {
    if REACH < 3 {
        // The four rows above the edge and the four below it.
        let first = place.wrapping_sub(4 * stride);
        let Some(mut w) = Window::<8, 8, u16>::over(data, first, stride) else {
            return;
        };
        let near = eight(|k| V::from_words(has, &w.row(k)));
        let filtered = across::<V, REACH>(has, near, k, || near);
        give_rows(&mut w, filtered);
    } else {
        let first = place.wrapping_sub(8 * stride);
        let Some(mut w) = Window::<8, 16, u16>::over(data, first, stride) else {
            return;
        };
        let near = eight(|k| V::from_words(has, &w.row(4 + k)));
        let far = || eight(|k| V::from_words(has, &w.row(if k < 4 { k } else { 8 + k })));
        let filtered = across::<V, REACH>(has, near, k, far);
        give_rows(&mut w, filtered);
    }
}

/// Writes what an edge's rows became over those of the window around it, the edge being in
/// the middle.
#[inline(always)]
fn give_rows<V: Lanes, const N: usize>(w: &mut Window<'_, 8, N, u16>, filtered: Filtered<V>) {
    let q0 = N / 2;
    match filtered {
        Filtered::Same => {}
        Filtered::Two([p1, p0, a, b]) => {
            w.put(q0 - 2, 0, p1.words());
            w.put(q0 - 1, 0, p0.words());
            w.put(q0, 0, a.words());
            w.put(q0 + 1, 0, b.words());
        }
        Filtered::Three([_, p2, p1, p0, a, b, c, _]) => {
            w.put(q0 - 3, 0, p2.words());
            w.put(q0 - 2, 0, p1.words());
            w.put(q0 - 1, 0, p0.words());
            w.put(q0, 0, a.words());
            w.put(q0 + 1, 0, b.words());
            w.put(q0 + 2, 0, c.words());
        }
        Filtered::Seven([_, rows @ .., _]) => {
            for (k, lane) in rows.into_iter().enumerate() {
                w.put(1 + k, 0, lane.words());
            }
        }
    }
}

/// The eight samples from `at` on of each row of `w`, as columns.
#[inline(always)]
fn columns<V: Lanes, const W: usize>(has: V::Has, w: &Window<'_, W, 8, u16>, at: usize) -> [V; 8] {
    V::turned(eight(|line| {
        let row = w.row(line);
        let part = row.get(at..).and_then(|row| row.first_chunk());
        V::from_words(has, part.unwrap_or(&[0; 8]))
    }))
}

/// Writes the eight columns `v` from sample `at` on of each row of `w`.
#[inline(always)]
fn give<V: Lanes, const W: usize>(w: &mut Window<'_, W, 8, u16>, at: usize, v: [V; 8]) {
    let [a, b, c, d, e, f, g, h] = V::turned(v);
    w.put(0, at, a.words());
    w.put(1, at, b.words());
    w.put(2, at, c.words());
    w.put(3, at, d.words());
    w.put(4, at, e.words());
    w.put(5, at, f.words());
    w.put(6, at, g.words());
    w.put(7, at, h.words());
}

/// Filters across an edge down a column, eight rows from the one of `place`, where the first
/// `q0` is.
#[inline(always)]
pub(super) fn beside<V: Lanes, const REACH: u8>(
    has: V::Has,
    (data, stride): (&mut [u16], usize),
    place: usize,
    k: Strength,
) {
    if REACH < 3 {
        let first = place.wrapping_sub(4);
        let Some(mut w) = Window::<8, 8, u16>::over(data, first, stride) else {
            return;
        };
        let near = columns::<V, 8>(has, &w, 0);
        let filtered = across::<V, REACH>(has, near, k, || near);
        give_columns(&mut w, near, filtered);
    } else {
        let first = place.wrapping_sub(8);
        let Some(mut w) = Window::<16, 8, u16>::over(data, first, stride) else {
            return;
        };
        let near = columns::<V, 16>(has, &w, 4);
        let far = || {
            let p = columns::<V, 16>(has, &w, 0);
            let q = columns::<V, 16>(has, &w, 8);
            [p[0], p[1], p[2], p[3], q[4], q[5], q[6], q[7]]
        };
        let filtered = across::<V, REACH>(has, near, k, far);
        give_columns(&mut w, near, filtered);
    }
}

/// Writes what an edge's columns became over those of the window around it, the edge being in
/// the middle and `near` the four each side of it as they were.
#[inline(always)]
fn give_columns<V: Lanes, const W: usize>(
    w: &mut Window<'_, W, 8, u16>,
    near: [V; 8],
    filtered: Filtered<V>,
) {
    let q0 = W / 2;
    match filtered {
        Filtered::Same => {}
        Filtered::Two([p1, p0, a, b]) => {
            let [p3, p2, .., q2, q3] = near;
            give(w, q0 - 4, [p3, p2, p1, p0, a, b, q2, q3]);
        }
        Filtered::Three(v) => give(w, q0 - 4, v),
        Filtered::Seven([a, b, c, d, e, f, g, h, q @ ..]) => {
            give(w, 0, [a, b, c, d, e, f, g, h]);
            give(w, q0, q);
        }
    }
}

#[cfg(test)]
mod tests;
