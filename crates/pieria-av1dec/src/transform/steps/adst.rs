//! The inverse ADSTs of 8 and 16 points (7.13.2.6 to 7.13.2.8): the permutations of their
//! entries, their first rotations and the steps between.

use super::{Held, Lanes, b, b_half, h};
use crate::util::put;

/// Where the inverse ADST output array permutation process takes entry `i` of `1 << n` from.
#[inline(always)]
fn adst_from(n: u32, i: usize) -> usize {
    let bit = |k: usize| (i >> k) & 1;
    let place =
        ((bit(0) ^ bit(1)) << 3) | ((bit(1) ^ bit(2)) << 2) | ((bit(2) ^ bit(3)) << 1) | bit(3);
    place >> (4 - n)
}

/// The inverse ADST input array permutation process and the first rotations for `N` points:
/// what the steps between run over, before [`permuted`].
#[inline(always)]
fn begun<V: Lanes, const N: usize, const HALF: bool>(
    t: &[V],
    first: i32,
    step: i32,
) -> Option<[V; N]> {
    let from = *t.first_chunk::<N>()?;
    let mut u = from;
    each!(i < 16 => {
        if i < N {
            let from = from.get(if i & 1 == 1 { i - 1 } else { N - i - 1 });
            from.into_iter().for_each(|&v| put(&mut u, i, v));
        }
    });
    each!(i < 8 => {
        if i < N / 2 {
            let angle = first - step * i as i32;
            b_half::<V, HALF>(&mut u, (2 * i, 2 * i + 1), angle, true, 4 * i >= N);
        }
    });
    Some(u)
}

/// The inverse ADST output array permutation process for `N`, `1 << n`, points: `u` to `t`.
#[inline(always)]
fn permuted<V: Lanes, const N: usize>(t: &mut [V], n: u32, u: &[V; N]) {
    each!(i < 16 => {
        if let (true, Some(&v)) = (i < N, u.get(adst_from(n, i))) {
            put(t, i, if i & 1 == 1 { v.negated() } else { v });
        }
    });
}

/// The steps of [`adst8`] between its permutations.
#[cfg_attr(not(debug_assertions), inline(always))]
fn adst8_steps<V: Lanes>(t: &mut [V; 8], held: Held) {
    each!(i < 4 => {
        h(t, i, 4 + i, false, held);
    });
    each!(i < 2 => {
        b(t, 4 + 3 * i, 5 + i, 48 - 32 * i as i32, true);
    });
    each!(i < 2 => {
        each!(j < 2 => {
            h(t, 4 * j + i, 2 + 4 * j + i, false, held);
        });
    });
    each!(i < 2 => {
        b(t, 2 + 4 * i, 3 + 4 * i, 32, true);
    });
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn adst8<V: Lanes, const HALF: bool>(t: &mut [V], held: Held) {
    if let Some(mut u) = begun::<V, 8, HALF>(t, 60, 16) {
        adst8_steps(&mut u, held);
        permuted(t, 3, &u);
    }
}

/// The steps of [`adst16`] between its permutations.
#[cfg_attr(not(debug_assertions), inline(always))]
fn adst16_steps<V: Lanes>(t: &mut [V; 16], held: Held) {
    each!(i < 8 => {
        h(t, i, 8 + i, false, held);
    });
    each!(i < 2 => {
        b(t, 8 + 2 * i, 9 + 2 * i, 56 - 32 * i as i32, true);
        b(t, 13 + 2 * i, 12 + 2 * i, 8 + 32 * i as i32, true);
    });
    each!(i < 4 => {
        each!(j < 2 => {
            h(t, 8 * j + i, 4 + 8 * j + i, false, held);
        });
    });
    each!(i < 2 => {
        each!(j < 2 => {
            let angle = 48 - 32 * i as i32;
            b(t, 4 + 8 * j + 3 * i, 5 + 8 * j + i, angle, true);
        });
    });
    each!(i < 2 => {
        each!(j < 4 => {
            h(t, 4 * j + i, 2 + 4 * j + i, false, held);
        });
    });
    each!(i < 4 => {
        b(t, 2 + 4 * i, 3 + 4 * i, 32, true);
    });
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn adst16<V: Lanes, const HALF: bool>(t: &mut [V], held: Held) {
    if let Some(mut u) = begun::<V, 16, HALF>(t, 62, 8) {
        adst16_steps(&mut u, held);
        permuted(t, 4, &u);
    }
}
