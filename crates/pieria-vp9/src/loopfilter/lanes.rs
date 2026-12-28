//! The sample filtering process (8.8.5) on eight lines across an edge at once: each value a
//! lane of eight numbers, one for each line, and each choice the specification makes for a
//! line a mask over the lanes. The lanes are vector registers where the processor has them
//! and arrays otherwise ([`Lanes`]). [`super::lines`] words the same process a line at a
//! time, and the tests compare them.
//!
//! The numbers are of 16 bits at every bit depth: a sample of 12 bits and its differences
//! fit with their signs, and the sum of the sixteen samples of the widest filter fits
//! without one, so that sum is shifted as an unsigned number.

use super::lines::Strength;
use crate::simd::Lanes;

/// How many lines are filtered at once.
#[cfg(any(test, feature = "twins"))]
pub(crate) const LINES: usize = 8;

/// All ones where the two values differ by more than `limit`.
#[inline(always)]
fn apart<V: Lanes>(a: V, b: V, limit: V) -> V {
    a.minus(b).larger(b.minus(a)).above(limit)
}

/// The masks of the filter mask process (8.8.5.1), each all ones where its filter isn't
/// for a line: where the edge isn't filtered at all, where it has high variance, and where
/// four and eight samples each side aren't flat.
struct Masks<V> {
    outside: V,
    hev: V,
    rough: V,
    rough2: V,
}

#[inline(always)]
fn masks<V: Lanes>(has: V::Has, v: &[V; 16], size: u8, k: Strength) -> Masks<V> {
    let shift = k.bit_depth - 8;
    let splat = |x: i32| V::splat(has, x as i16);
    let (limit, blimit, thresh) = (
        splat(k.limit << shift),
        splat(k.blimit << shift),
        splat(k.thresh << shift),
    );
    let one = splat(1 << shift);
    let [_, _, _, _, p3, p2, p1, p0, q0, q1, q2, q3, ..] = *v;
    let mut outside = apart(p3, p2, limit).or(apart(p2, p1, limit));
    outside = outside.or(apart(p1, p0, limit)).or(apart(q1, q0, limit));
    outside = outside.or(apart(q2, q1, limit)).or(apart(q3, q2, limit));
    let across = p0.minus(q0).larger(q0.minus(p0));
    let beside = p1.minus(q1).larger(q1.minus(p1)).shr(1);
    outside = outside.or(across.plus(across).plus(beside).above(blimit));
    let hev = apart(p1, p0, thresh).or(apart(q1, q0, thresh));
    let mut rough = outside;
    if size >= 1 {
        rough = rough.or(apart(p1, p0, one)).or(apart(q1, q0, one));
        rough = rough.or(apart(p2, p0, one)).or(apart(q2, q0, one));
        rough = rough.or(apart(p3, p0, one)).or(apart(q3, q0, one));
    }
    let mut rough2 = rough;
    if size >= 2 {
        for far in v.iter().take(4) {
            rough2 = rough2.or(apart(*far, p0, one));
        }
        for far in v.iter().skip(12) {
            rough2 = rough2.or(apart(*far, q0, one));
        }
    }
    Masks {
        outside,
        hev,
        rough,
        rough2,
    }
}

/// The narrow filter process (8.8.5.2): `p1`, `p0`, `q0` and `q1` filtered.
#[inline(always)]
fn narrow<V: Lanes>(has: V::Has, v: &[V; 16], hev: V, bit_depth: u32) -> [V; 4] {
    let splat = |x: i32| V::splat(has, x as i16);
    let half = 1 << (bit_depth - 1);
    let (low, high, bias) = (
        splat(-half),
        splat(half - 1),
        splat(0x80 << (bit_depth - 8)),
    );
    let clamp = |x: V| x.larger(low).smaller(high);
    let [.., p1, p0, q0, q1, _, _, _, _, _, _] = *v;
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

/// The wide filter process (8.8.5.3) with `N` samples each side of the middle one: the
/// `2 * N` samples around the edge filtered, from `p` of `N - 1`.
#[inline(always)]
pub(super) fn wide<V: Lanes, const N: usize>(has: V::Has, v: &[V; 16], log2_size: u32) -> [V; 14] {
    let zero = V::splat(has, 0);
    let at = |k: isize| {
        let k = k.clamp(-(N as isize) - 1, N as isize);
        v.get((8 + k) as usize).copied().unwrap_or(zero)
    };
    let n = N as isize;
    // The sum of the taps around the first sample; each next one drops a tap and takes one.
    let mut window = V::splat(has, 1 << (log2_size - 1));
    for j in -n..=n {
        window = window.plus(at(-n + j));
    }
    let mut out = [zero; 14];
    for (slot, i) in out.iter_mut().zip(-n..n) {
        *slot = window.plus(at(i)).shr_unsigned(log2_size);
        window = window.minus(at(i - n)).plus(at(i + 1 + n));
    }
    out
}

/// Filters the eight samples each side of an edge on eight lines (`v[ 7 ]` is `p0`,
/// `v[ 8 ]` is `q0`), with a filter of `size` at most (0 for 4 samples, 1 for 8, 2 for 16).
/// Says how many samples each side of the edge may have changed.
#[inline(always)]
pub(crate) fn filter<V: Lanes>(has: V::Has, v: &mut [V; 16], size: u8, k: Strength) -> usize {
    let m = masks(has, v, size, k);
    // Most edges need no filter on any line, or not the widest ones.
    if m.outside.all() {
        return 0;
    }
    let old = *v;
    if size == 0 || m.rough.any() {
        let filtered = narrow(has, v, m.hev, k.bit_depth);
        for (slot, new) in v.iter_mut().skip(6).zip(filtered) {
            *slot = slot.pick(m.outside, new);
        }
    }
    if size == 0 || m.rough.all() {
        return 2;
    }
    let eight = wide::<V, 3>(has, &old, 3);
    for (slot, new) in v.iter_mut().skip(5).zip(eight).take(6) {
        *slot = slot.pick(m.rough, new);
    }
    if size == 1 || m.rough2.all() {
        return 3;
    }
    let sixteen = wide::<V, 7>(has, &old, 4);
    for (slot, new) in v.iter_mut().skip(1).zip(sixteen) {
        *slot = slot.pick(m.rough2, new);
    }
    7
}

#[cfg(test)]
mod tests;
