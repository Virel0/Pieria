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

/// `$body` for each `$i` below a count, from 0 on, written out once for each. The compiler
/// leaves a loop over a transform's entries a loop, and then works out each entry's angle,
/// its cosine and its places again for every row or column of every block; written out,
/// they are numbers in the code.
///
/// With debug assertions it is a loop all the same: a build that optimizes nothing gives
/// every copy of the body its own part of the stack, and a transform of 64 points with all
/// its steps written out doesn't fit a thread's. Nor are the transforms put into one another
/// there, for the same reason.
macro_rules! each {
    ($i:ident < 2 => $body:expr) => { each!(@ $i [0, 1] $body) };
    ($i:ident < 4 => $body:expr) => { each!(@ $i [0, 1, 2, 3] $body) };
    ($i:ident < 8 => $body:expr) => { each!(@ $i [0, 1, 2, 3, 4, 5, 6, 7] $body) };
    ($i:ident < 16 => $body:expr) => {
        each!(@ $i [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15] $body)
    };
    ($i:ident < 32 => $body:expr) => {
        each!(@ $i [
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
            24, 25, 26, 27, 28, 29, 30, 31
        ] $body)
    };
    (@ $i:ident [$($n:literal),*] $body:expr) => {{
        #[cfg(debug_assertions)]
        for $i in [$($n),*] {
            let $i: usize = $i;
            $body
        }
        #[cfg(not(debug_assertions))]
        {
            $({
                let $i: usize = $n;
                $body
            })*
        }
    }};
}

mod adst;

use adst::{adst8, adst16};

/// `brev( numBits, x )`.
const fn brev(bits: u32, x: usize) -> usize {
    let (mut t, mut i) = (0, 0);
    while i < bits {
        t += ((x >> i) & 1) << (bits - 1 - i);
        i += 1;
    }
    t
}

/// `brev( BITS, i )` for each `i` below `M`, worked out when the crate is built: the loops
/// over the entries of the larger transforms aren't unrolled, and worked it out for each
/// entry of each row or column.
struct Reversed<const M: usize, const BITS: u32>;

impl<const M: usize, const BITS: u32> Reversed<M, BITS> {
    #[allow(
        clippy::indexing_slicing,
        reason = "a constant can't use get; i stays below the array's length"
    )]
    const ALL: [u8; M] = {
        let (mut all, mut i) = ([0; M], 0);
        while i < M {
            all[i] = brev(BITS, i) as u8;
            i += 1;
        }
        all
    };

    /// `brev( BITS, i )`.
    #[inline(always)]
    fn of(i: usize) -> usize {
        usize::from(at(&Self::ALL, i))
    }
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

/// The even entries of `t` and the odd ones, permuted, for the inverse DCT of `N` points: that
/// of `M` points, half as many, runs over the even ones, and steps of their own over the odd
/// ones, before [`joined`]. With `HALF` in what runs them the second half of `t` is zero.
///
/// The functions between are called by name: one handed over as a value is compiled apart from
/// the function that asks for the instructions, and every one of them in it is a call.
#[inline(always)]
fn apart<V: Lanes, const M: usize, const BITS: u32>(t: &[V]) -> Option<([V; M], [V; M])> {
    let &any = t.first()?;
    let entry = |i: usize| t.get(i).copied().unwrap_or(any);
    let (mut evens, mut odds) = ([any; M], [any; M]);
    each!(i < 32 => {
        if i < M {
            put(&mut evens, i, entry(2 * i));
            // The array permutation process puts entry brev( n, i ) at place i.
            put(&mut odds, i, entry(2 * Reversed::<M, BITS>::of(i) + 1));
        }
    });
    Some((evens, odds))
}

/// The last steps of the inverse DCT of `2 * M` points: what the two halves of [`apart`] came
/// to, joined in `t`.
#[inline(always)]
fn joined<V: Lanes, const M: usize>(t: &mut [V], evens: &[V; M], odds: &[V; M], held: Held) {
    each!(i < 32 => {
        if let (Some(&even), Some(&o)) = (evens.get(i), M.checked_sub(i + 1).and_then(|k| odds.get(k))) {
            let (x, y) = even.sum_difference(o, held);
            put(t, i, x);
            put(t, 2 * M - 1 - i, y);
        }
    });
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
#[cfg_attr(not(debug_assertions), inline(always))]
fn dct8_odd<V: Lanes, const HALF: bool>(t: &mut [V; 4], held: Held) {
    b_half::<V, HALF>(t, (0, 3), 56, false, true);
    b_half::<V, HALF>(t, (1, 2), 24, false, false);
    h(t, 0, 1, false, held);
    h(t, 2, 3, true, held);
    b(t, 2, 1, 32, true);
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn dct8<V: Lanes, const HALF: bool>(t: &mut [V], held: Held) {
    let Some((mut evens, mut odds)) = apart::<V, 4, 2>(t) else {
        return;
    };
    dct4::<V, HALF>(&mut evens, held);
    dct8_odd::<V, HALF>(&mut odds, held);
    joined(t, &evens, &odds, held);
}

/// The steps of the odd entries of [`dct16`].
#[cfg_attr(not(debug_assertions), inline(always))]
fn dct16_odd<V: Lanes, const HALF: bool>(t: &mut [V; 8], held: Held) {
    each!(i < 4 => {
        let angle = 12 + ((Reversed::<4, 2>::of(3 - i) as i32) << 4);
        b_half::<V, HALF>(t, (i, 7 - i), angle, false, i & 1 == 0);
    });
    each!(i < 4 => {
        h(t, 2 * i, 2 * i + 1, i & 1 == 1, held);
    });
    each!(i < 2 => {
        b(t, 6 - i, 1 + i, 48 + 64 * i as i32, true);
    });
    each!(i < 2 => {
        each!(j < 2 => {
            h(t, 4 * i + j, 3 + 4 * i - j, i == 1, held);
        });
    });
    each!(i < 2 => {
        b(t, 5 - i, 2 + i, 32, true);
    });
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn dct16<V: Lanes, const HALF: bool>(t: &mut [V], held: Held) {
    let Some((mut evens, mut odds)) = apart::<V, 8, 3>(t) else {
        return;
    };
    dct8::<V, HALF>(&mut evens, held);
    dct16_odd::<V, HALF>(&mut odds, held);
    joined(t, &evens, &odds, held);
}

/// The steps of the odd entries of [`dct32`].
#[cfg_attr(not(debug_assertions), inline(always))]
fn dct32_odd<V: Lanes, const HALF: bool>(t: &mut [V; 16], held: Held) {
    each!(i < 8 => {
        let angle = 6 + ((Reversed::<8, 3>::of(7 - i) as i32) << 3);
        b_half::<V, HALF>(t, (i, 15 - i), angle, false, i & 1 == 0);
    });
    each!(i < 8 => {
        h(t, 2 * i, 2 * i + 1, i & 1 == 1, held);
    });
    each!(i < 2 => {
        each!(j < 2 => {
            let angle = 24 + ((j as i32) << 6) + ((1 - i as i32) << 5);
            b(t, 14 - 4 * i - j, 1 + 4 * i + j, angle, true);
        });
    });
    each!(i < 4 => {
        each!(j < 2 => {
            h(t, 4 * i + j, 3 + 4 * i - j, i & 1 == 1, held);
        });
    });
    each!(i < 4 => {
        b(t, 13 - i, 2 + i, 48 + (i as i32 >> 1) * 64, true);
    });
    each!(i < 2 => {
        each!(j < 4 => {
            h(t, i * 8 + j, 7 + i * 8 - j, i == 1, held);
        });
    });
    each!(i < 4 => {
        b(t, 11 - i, 4 + i, 32, true);
    });
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn dct32<V: Lanes, const HALF: bool>(t: &mut [V], held: Held) {
    let Some((mut evens, mut odds)) = apart::<V, 16, 4>(t) else {
        return;
    };
    dct16::<V, HALF>(&mut evens, held);
    dct32_odd::<V, HALF>(&mut odds, held);
    joined(t, &evens, &odds, held);
}

/// The steps of the odd entries of [`dct64`].
#[cfg_attr(not(debug_assertions), inline(always))]
fn dct64_odd<V: Lanes>(t: &mut [V; 32], held: Held) {
    each!(i < 16 => {
        let angle = 63 - 4 * Reversed::<16, 4>::of(i) as i32;
        b_half::<V, true>(t, (i, 31 - i), angle, false, i & 1 == 0);
    });
    each!(i < 16 => {
        h(t, i * 2, 1 + i * 2, i & 1 == 1, held);
    });
    each!(i < 4 => {
        each!(j < 2 => {
            let angle = 60 - 16 * Reversed::<4, 2>::of(i) as i32 + 64 * j as i32;
            b(t, 30 - i * 4 - j, 1 + i * 4 + j, angle, true);
        });
    });
    each!(i < 8 => {
        each!(j < 2 => {
            h(t, i * 4 + j, 3 + i * 4 - j, i & 1 == 1, held);
        });
    });
    each!(i < 2 => {
        each!(j < 4 => {
            let angle = 56 - 32 * i as i32 + (j as i32 >> 1) * 64;
            b(t, 29 - i * 8 - j, 2 + i * 8 + j, angle, true);
        });
    });
    each!(i < 4 => {
        each!(j < 4 => {
            h(t, 8 * i + j, 7 + 8 * i - j, i & 1 == 1, held);
        });
    });
    each!(i < 8 => {
        b(t, 27 - i, 4 + i, if i < 4 { 48 } else { 112 }, true);
    });
    each!(i < 8 => {
        h(t, i, 15 - i, false, held);
        h(t, 16 + i, 31 - i, true, held);
    });
    each!(i < 8 => {
        b(t, 23 - i, 8 + i, 32, true);
    });
}

/// The inverse DCT of 64 points, whose second half is always zero.
#[cfg_attr(not(debug_assertions), inline(always))]
fn dct64<V: Lanes>(t: &mut [V], held: Held) {
    let Some((mut evens, mut odds)) = apart::<V, 32, 5>(t) else {
        return;
    };
    dct32::<V, true>(&mut evens, held);
    dct64_odd::<V>(&mut odds, held);
    joined(t, &evens, &odds, held);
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
