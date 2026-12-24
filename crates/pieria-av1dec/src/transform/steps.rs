//! The one-dimensional inverse transforms (7.13.2) on several rows or columns at once: every
//! value of the working array `T` is a [`Lanes`], one value for each row or column.
//!
//! The specification lists the inverse DCT's steps for all sizes together. Here a DCT of N
//! points is one of N/2 points over the even entries and the steps that touch the odd ones
//! alone, then the last `H` steps that join them: the same steps on the same values, in
//! another order where they don't touch each other. The tests hold every size to the
//! specification's list.

use crate::util::{at, put};
use pieria_av1_tables::COS128_LOOKUP;

/// The bits the values are held to: the least and the largest of them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Held {
    pub(crate) low: i32,
    pub(crate) high: i32,
}

impl Held {
    /// What a signed integer of `bits` bits holds.
    pub(crate) fn to(bits: u32) -> Self {
        let high = (1 << (bits - 1)) - 1;
        Self {
            low: -high - 1,
            high,
        }
    }
}

/// One entry of the working array for each of several rows or columns.
pub(crate) trait Lanes: Copy {
    /// What says that the processor has the instructions these lanes are worked on with. None
    /// are made without it.
    type Has: Copy;
    /// How many rows or columns there are.
    const COUNT: usize;

    /// The first [`Lanes::COUNT`] of `from`, zeros for those missing.
    fn from_coefs(has: Self::Has, from: &[i32]) -> Self;
    /// The same of values between the two passes.
    fn from_mids(has: Self::Has, from: &[i16]) -> Self;

    /// The two sums of `B( )`: `self * cos - other * sin` and `self * sin + other * cos`,
    /// each through `Round2( x, 12 )`.
    fn rotated(self, other: Self, cos: i32, sin: i32) -> (Self, Self);
    /// `Round2( self * by, 12 )`.
    fn scaled(self, by: i32) -> Self;
    /// The sum and the difference of `H( )`, held to `held`.
    fn sum_difference(self, other: Self, held: Held) -> (Self, Self);
    /// The values with their signs changed.
    fn negated(self) -> Self;
    /// The values times `1 << by`.
    fn shifted(self, by: u32) -> Self;
    /// The inverse ADST4 process (7.13.2.6).
    fn adst4(t: [Self; 4]) -> [Self; 4];

    /// [`inverse`], compiled for the instructions these lanes use.
    #[inline(never)]
    fn inverse(kind: Kind, n: u32, end: usize, t: &mut [Self; 64], held: Held) {
        inverse(kind, n, end, t, held);
    }

    /// Writes column `t[ i ]` of a block of [`Lanes::COUNT`] rows, or of the columns `t` has
    /// from its end if `reversed`, into `mids`, whose rows are `stride` apart: each value
    /// through `Round2( x, shift )` and held to 16 bits.
    fn put_mids(t: &[Self], reversed: bool, shift: u32, mids: &mut [i16], stride: usize);
    /// Adds the values, each through `Round2( x, 4 )`, to samples of up to `max`.
    fn add_to<T: crate::plane::Sample>(self, samples: &mut [T], max: u16);
}

/// `cos128( angle )`.
#[inline(always)]
pub(crate) fn cos128(angle: i32) -> i32 {
    let a = angle & 255;
    let look = |i: i32| i32::from(at(&COS128_LOOKUP, i as usize));
    match a {
        0..=64 => look(a),
        65..=128 => -look(128 - a),
        129..=192 => -look(a - 128),
        _ => look(256 - a),
    }
}

/// `sin128( angle )`.
#[inline(always)]
pub(crate) fn sin128(angle: i32) -> i32 {
    cos128(angle - 64)
}

/// `brev( numBits, x )`.
#[inline(always)]
fn brev(bits: u32, x: usize) -> usize {
    (0..bits).fold(0, |t, i| t + (((x >> i) & 1) << (bits - 1 - i)))
}

/// `B( a, b, angle, flip )`.
#[inline(always)]
fn b<V: Lanes>(t: &mut [V], a: usize, bb: usize, angle: i32, flip: bool) {
    let (Some(&x), Some(&y)) = (t.get(a), t.get(bb)) else {
        return;
    };
    let (x, y) = x.rotated(y, cos128(angle), sin128(angle));
    let (x, y) = if flip { (y, x) } else { (x, y) };
    put(t, a, x);
    put(t, bb, y);
}

/// `B( a, b, angle, flip )` where one entry is known to be zero if `HALF`: `b` if `first`,
/// `a` otherwise.
#[inline(always)]
fn b_half<V: Lanes, const HALF: bool>(
    t: &mut [V],
    (a, bb): (usize, usize),
    angle: i32,
    flip: bool,
    first: bool,
) {
    if !HALF {
        return b(t, a, bb, angle, flip);
    }
    let (cos, sin) = (cos128(angle), sin128(angle));
    let Some(v) = t.get(if first { a } else { bb }) else {
        return;
    };
    let (x, y) = if first {
        (v.scaled(cos), v.scaled(sin))
    } else {
        (v.scaled(-sin), v.scaled(cos))
    };
    let (x, y) = if flip { (y, x) } else { (x, y) };
    put(t, a, x);
    put(t, bb, y);
}

/// `H( a, b, flip )`.
#[inline(always)]
fn h<V: Lanes>(t: &mut [V], a: usize, bb: usize, flip: bool, held: Held) {
    let (a, bb) = if flip { (bb, a) } else { (a, bb) };
    let (Some(&x), Some(&y)) = (t.get(a), t.get(bb)) else {
        return;
    };
    let (x, y) = x.sum_difference(y, held);
    put(t, a, x);
    put(t, bb, y);
}

/// The inverse DCT of `N` points in place; with `HALF` the second half of `t` is zero.
/// `half` runs the DCT of the even entries, and `odd` the steps of the odd ones, `M` being
/// half of `N`.
#[inline(always)]
fn dct<V: Lanes, const N: usize, const M: usize>(
    t: &mut [V],
    held: Held,
    bits: u32,
    half: impl Fn(&mut [V], Held),
    odd: impl Fn(&mut [V; M], Held),
) {
    let Some(&any) = t.first() else {
        return;
    };
    let entry = |i: usize| t.get(i).copied().unwrap_or(any);
    let (mut evens, mut odds) = ([any; M], [any; M]);
    for (i, (even, o)) in evens.iter_mut().zip(&mut odds).enumerate() {
        *even = entry(2 * i);
        // The array permutation process puts entry brev( n, i ) at place i.
        *o = entry(2 * brev(bits - 1, i) + 1);
    }
    half(&mut evens, held);
    odd(&mut odds, held);
    for (i, (&even, &o)) in evens.iter().zip(odds.iter().rev()).enumerate() {
        let (x, y) = even.sum_difference(o, held);
        put(t, i, x);
        put(t, N - 1 - i, y);
    }
}

#[inline(always)]
fn dct4<V: Lanes, const HALF: bool>(t: &mut [V], held: Held) {
    let Some(&[a, b, c, d]) = t.first_chunk() else {
        return;
    };
    let mut u = [a, c, b, d];
    b_half::<V, HALF>(&mut u, (0, 1), 32, true, true);
    b_half::<V, HALF>(&mut u, (2, 3), 48, false, true);
    h(&mut u, 0, 3, false, held);
    h(&mut u, 1, 2, false, held);
    for (to, v) in t.iter_mut().zip(u) {
        *to = v;
    }
}

/// The steps of the odd entries of [`dct8`].
#[inline(always)]
fn dct8_odd<V: Lanes, const HALF: bool>(t: &mut [V; 4], held: Held) {
    b_half::<V, HALF>(t, (0, 3), 56, false, true);
    b_half::<V, HALF>(t, (1, 2), 24, false, false);
    h(t, 0, 1, false, held);
    h(t, 2, 3, true, held);
    b(t, 2, 1, 32, true);
}

#[inline(always)]
fn dct8<V: Lanes, const HALF: bool>(t: &mut [V], held: Held) {
    dct::<V, 8, 4>(t, held, 3, dct4::<V, HALF>, dct8_odd::<V, HALF>);
}

/// The steps of the odd entries of [`dct16`].
#[inline(always)]
fn dct16_odd<V: Lanes, const HALF: bool>(t: &mut [V; 8], held: Held) {
    for i in 0..4 {
        let angle = 12 + ((brev(2, 3 - i) as i32) << 4);
        b_half::<V, HALF>(t, (i, 7 - i), angle, false, i & 1 == 0);
    }
    for i in 0..4 {
        h(t, 2 * i, 2 * i + 1, i & 1 == 1, held);
    }
    for i in 0..2 {
        b(t, 6 - i, 1 + i, 48 + 64 * i as i32, true);
    }
    for i in 0..2 {
        for j in 0..2 {
            h(t, 4 * i + j, 3 + 4 * i - j, i == 1, held);
        }
    }
    for i in 0..2 {
        b(t, 5 - i, 2 + i, 32, true);
    }
}

#[inline(always)]
fn dct16<V: Lanes, const HALF: bool>(t: &mut [V], held: Held) {
    dct::<V, 16, 8>(t, held, 4, dct8::<V, HALF>, dct16_odd::<V, HALF>);
}

/// The steps of the odd entries of [`dct32`].
#[inline(always)]
fn dct32_odd<V: Lanes, const HALF: bool>(t: &mut [V; 16], held: Held) {
    for i in 0..8 {
        let angle = 6 + ((brev(3, 7 - i) as i32) << 3);
        b_half::<V, HALF>(t, (i, 15 - i), angle, false, i & 1 == 0);
    }
    for i in 0..8 {
        h(t, 2 * i, 2 * i + 1, i & 1 == 1, held);
    }
    for i in 0..2 {
        for j in 0..2 {
            let angle = 24 + ((j as i32) << 6) + ((1 - i as i32) << 5);
            b(t, 14 - 4 * i - j, 1 + 4 * i + j, angle, true);
        }
    }
    for i in 0..4 {
        for j in 0..2 {
            h(t, 4 * i + j, 3 + 4 * i - j, i & 1 == 1, held);
        }
    }
    for i in 0..4 {
        b(t, 13 - i, 2 + i, 48 + (i as i32 >> 1) * 64, true);
    }
    for i in 0..2 {
        for j in 0..4 {
            h(t, i * 8 + j, 7 + i * 8 - j, i == 1, held);
        }
    }
    for i in 0..4 {
        b(t, 11 - i, 4 + i, 32, true);
    }
}

#[inline(always)]
fn dct32<V: Lanes, const HALF: bool>(t: &mut [V], held: Held) {
    dct::<V, 32, 16>(t, held, 5, dct16::<V, HALF>, dct32_odd::<V, HALF>);
}

/// The steps of the odd entries of [`dct64`].
#[inline(always)]
fn dct64_odd<V: Lanes>(t: &mut [V; 32], held: Held) {
    for i in 0..16 {
        let angle = 63 - 4 * brev(4, i) as i32;
        b_half::<V, true>(t, (i, 31 - i), angle, false, i & 1 == 0);
    }
    for i in 0..16 {
        h(t, i * 2, 1 + i * 2, i & 1 == 1, held);
    }
    for i in 0..4 {
        for j in 0..2 {
            let angle = 60 - 16 * brev(2, i) as i32 + 64 * j as i32;
            b(t, 30 - i * 4 - j, 1 + i * 4 + j, angle, true);
        }
    }
    for i in 0..8 {
        for j in 0..2 {
            h(t, i * 4 + j, 3 + i * 4 - j, i & 1 == 1, held);
        }
    }
    for i in 0..2 {
        for j in 0..4 {
            let angle = 56 - 32 * i as i32 + (j as i32 >> 1) * 64;
            b(t, 29 - i * 8 - j, 2 + i * 8 + j, angle, true);
        }
    }
    for i in 0..4 {
        for j in 0..4 {
            h(t, 8 * i + j, 7 + 8 * i - j, i & 1 == 1, held);
        }
    }
    for i in 0..8 {
        b(t, 27 - i, 4 + i, if i < 4 { 48 } else { 112 }, true);
    }
    for i in 0..8 {
        h(t, i, 15 - i, false, held);
        h(t, 16 + i, 31 - i, true, held);
    }
    for i in 0..8 {
        b(t, 23 - i, 8 + i, 32, true);
    }
}

/// The inverse DCT of 64 points, whose second half is always zero.
#[inline(always)]
fn dct64<V: Lanes>(t: &mut [V], held: Held) {
    dct::<V, 64, 32>(t, held, 6, dct32::<V, true>, dct64_odd::<V>);
}

/// Where the inverse ADST output array permutation process takes entry `i` of `1 << n` from.
#[inline(always)]
fn adst_from(n: u32, i: usize) -> usize {
    let bit = |k: usize| (i >> k) & 1;
    let place =
        ((bit(0) ^ bit(1)) << 3) | ((bit(1) ^ bit(2)) << 2) | ((bit(2) ^ bit(3)) << 1) | bit(3);
    place >> (4 - n)
}

/// The inverse ADST input array permutation process and the first rotations, then `steps`,
/// then the output permutation process, for `N`, `1 << n`, points.
#[inline(always)]
fn adst<V: Lanes, const N: usize, const HALF: bool>(
    t: &mut [V],
    n: u32,
    first: i32,
    step: i32,
    held: Held,
    steps: impl Fn(&mut [V; N], Held),
) {
    let Some(&(mut u)) = t.first_chunk::<N>() else {
        return;
    };
    let from = u;
    for (i, u) in u.iter_mut().enumerate() {
        let from = from.get(if i & 1 == 1 { i - 1 } else { N - i - 1 });
        from.into_iter().for_each(|&v| *u = v);
    }
    for i in 0..N / 2 {
        let angle = first - step * i as i32;
        b_half::<V, HALF>(&mut u, (2 * i, 2 * i + 1), angle, true, 4 * i >= N);
    }
    steps(&mut u, held);
    for (i, to) in t.iter_mut().take(N).enumerate() {
        let Some(&v) = u.get(adst_from(n, i)) else {
            return;
        };
        *to = if i & 1 == 1 { v.negated() } else { v };
    }
}

/// The steps of [`adst8`] between its permutations.
#[inline(always)]
fn adst8_steps<V: Lanes>(t: &mut [V; 8], held: Held) {
    for i in 0..4 {
        h(t, i, 4 + i, false, held);
    }
    for i in 0..2 {
        b(t, 4 + 3 * i, 5 + i, 48 - 32 * i as i32, true);
    }
    for i in 0..2 {
        for j in 0..2 {
            h(t, 4 * j + i, 2 + 4 * j + i, false, held);
        }
    }
    for i in 0..2 {
        b(t, 2 + 4 * i, 3 + 4 * i, 32, true);
    }
}

#[inline(always)]
fn adst8<V: Lanes, const HALF: bool>(t: &mut [V], held: Held) {
    adst::<V, 8, HALF>(t, 3, 60, 16, held, adst8_steps);
}

/// The steps of [`adst16`] between its permutations.
#[inline(always)]
fn adst16_steps<V: Lanes>(t: &mut [V; 16], held: Held) {
    for i in 0..8 {
        h(t, i, 8 + i, false, held);
    }
    for i in 0..2 {
        b(t, 8 + 2 * i, 9 + 2 * i, 56 - 32 * i as i32, true);
        b(t, 13 + 2 * i, 12 + 2 * i, 8 + 32 * i as i32, true);
    }
    for i in 0..4 {
        for j in 0..2 {
            h(t, 8 * j + i, 4 + 8 * j + i, false, held);
        }
    }
    for i in 0..2 {
        for j in 0..2 {
            let angle = 48 - 32 * i as i32;
            b(t, 4 + 8 * j + 3 * i, 5 + 8 * j + i, angle, true);
        }
    }
    for i in 0..2 {
        for j in 0..4 {
            h(t, 4 * j + i, 2 + 4 * j + i, false, held);
        }
    }
    for i in 0..4 {
        b(t, 2 + 4 * i, 3 + 4 * i, 32, true);
    }
}

#[inline(always)]
fn adst16<V: Lanes, const HALF: bool>(t: &mut [V], held: Held) {
    adst::<V, 16, HALF>(t, 4, 62, 8, held, adst16_steps);
}

/// Which one-dimensional transform a pass runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Dct,
    Adst,
    Identity,
}

/// The inverse transform of `kind` of the `1 << n` first entries of `t`, those from `end` on
/// being zero, its values held to `held`.
#[inline(always)]
pub(crate) fn inverse<V: Lanes>(kind: Kind, n: u32, end: usize, t: &mut [V; 64], held: Held) {
    let half = 2 * end <= 1 << n;
    match (kind, n, half) {
        (Kind::Dct, 2, false) => dct4::<V, false>(t, held),
        (Kind::Dct, 2, true) => dct4::<V, true>(t, held),
        (Kind::Dct, 3, false) => dct8::<V, false>(t, held),
        (Kind::Dct, 3, true) => dct8::<V, true>(t, held),
        (Kind::Dct, 4, false) => dct16::<V, false>(t, held),
        (Kind::Dct, 4, true) => dct16::<V, true>(t, held),
        (Kind::Dct, 5, false) => dct32::<V, false>(t, held),
        (Kind::Dct, 5, true) => dct32::<V, true>(t, held),
        (Kind::Dct, ..) => dct64(t, held),
        (Kind::Adst, 2, _) => {
            let [a, b, c, d, ..] = *t;
            for (to, v) in t.iter_mut().zip(V::adst4([a, b, c, d])) {
                *to = v;
            }
        }
        (Kind::Adst, 3, false) => adst8::<V, false>(t, held),
        (Kind::Adst, 3, true) => adst8::<V, true>(t, held),
        (Kind::Adst, _, false) => adst16::<V, false>(t, held),
        (Kind::Adst, _, true) => adst16::<V, true>(t, held),
        (Kind::Identity, ..) => {
            for v in t.iter_mut().take(end.min(1 << n)) {
                *v = match n {
                    2 => v.scaled(5793),
                    3 => v.shifted(1),
                    4 => v.scaled(11586),
                    _ => v.shifted(2),
                };
            }
        }
    }
}
