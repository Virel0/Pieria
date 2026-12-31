//! The kernels of the inverse transforms and of adding what they give to samples, written once over
//! the instructions [`ops`](super::ops) names.

use super::ops::*;
use super::window::Window;
use crate::transform::Block;

/// Four of the eight sums of `a` times `x` and `b` times `y`: the first, or the last if `HIGH`.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn by<const HIGH: bool>(a: W, b: W, x: i16, y: i16) -> D {
    if HIGH {
        products_high(a, b, x, y)
    } else {
        products(a, b, x, y)
    }
}

/// The 8-point transform (figure 157) of four of the eight columns of `d`, `round` added to
/// each sum and `more` to the last four. With `SHORT` the last four of `d` are 0.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn eight<const HIGH: bool, const SHORT: bool>(d: &[W; 8], round: i32, more: i32) -> [D; 8] {
    let round = doubles(round);
    let (even, odd);
    if SHORT {
        even = [
            by::<HIGH>(d[0], d[2], 12, 16),
            by::<HIGH>(d[0], d[2], 12, 6),
            by::<HIGH>(d[0], d[2], 12, -6),
            by::<HIGH>(d[0], d[2], 12, -16),
        ];
        odd = [
            by::<HIGH>(d[1], d[3], 16, 15),
            by::<HIGH>(d[1], d[3], 15, -4),
            by::<HIGH>(d[1], d[3], 9, -16),
            by::<HIGH>(d[1], d[3], 4, -9),
        ];
    } else {
        let a = by::<HIGH>(d[0], d[4], 12, 12);
        let b = by::<HIGH>(d[0], d[4], 12, -12);
        let c = by::<HIGH>(d[2], d[6], 16, 6);
        let e = by::<HIGH>(d[2], d[6], 6, -16);
        even = [added(a, c), added(b, e), taken(b, e), taken(a, c)];
        odd = [
            added(by::<HIGH>(d[1], d[3], 16, 15), by::<HIGH>(d[5], d[7], 9, 4)),
            added(
                by::<HIGH>(d[1], d[3], 15, -4),
                by::<HIGH>(d[5], d[7], -16, -9),
            ),
            added(
                by::<HIGH>(d[1], d[3], 9, -16),
                by::<HIGH>(d[5], d[7], 4, 15),
            ),
            added(
                by::<HIGH>(d[1], d[3], 4, -9),
                by::<HIGH>(d[5], d[7], 15, -16),
            ),
        ];
    }
    let even = even.map(|v| added(v, round));
    let below = if more == 0 {
        even
    } else {
        even.map(|v| added(v, doubles(more)))
    };
    [
        added(even[0], odd[0]),
        added(even[1], odd[1]),
        added(even[2], odd[2]),
        added(even[3], odd[3]),
        taken(below[3], odd[3]),
        taken(below[2], odd[2]),
        taken(below[1], odd[1]),
        taken(below[0], odd[0]),
    ]
}

/// The 4-point transform (figure 158) of four of the eight columns of `d`, `round` added.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn four<const HIGH: bool>(d: &[W; 4], round: i32) -> [D; 4] {
    let round = doubles(round);
    let a = added(by::<HIGH>(d[0], d[2], 17, 17), round);
    let b = added(by::<HIGH>(d[0], d[2], 17, -17), round);
    let c = by::<HIGH>(d[1], d[3], 22, 10);
    let e = by::<HIGH>(d[1], d[3], 10, -22);
    [added(a, c), added(b, e), taken(b, e), taken(a, c)]
}

/// The first pass over eight coefficients a row, given as columns: with `HALF` only the first
/// four rows aren't 0.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn first_eight<const HALF: bool, const SHORT: bool>(d: &[W; 8]) -> [W; 8] {
    let [a, b, c, d0, e, f, g, h] = eight::<false, SHORT>(d, 4, 0);
    if HALF {
        return [
            eighths(a, a),
            eighths(b, b),
            eighths(c, c),
            eighths(d0, d0),
            eighths(e, e),
            eighths(f, f),
            eighths(g, g),
            eighths(h, h),
        ];
    }
    let [a1, b1, c1, d1, e1, f1, g1, h1] = eight::<true, SHORT>(d, 4, 0);
    [
        eighths(a, a1),
        eighths(b, b1),
        eighths(c, c1),
        eighths(d0, d1),
        eighths(e, e1),
        eighths(f, f1),
        eighths(g, g1),
        eighths(h, h1),
    ]
}

/// The second pass down eight rows: with `HALF` only the first four columns are wanted, with
/// `SHORT` the last four rows are 0.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn second_eight<const HALF: bool, const SHORT: bool>(d: &[W; 8]) -> [W; 8] {
    let [a, b, c, d0, e, f, g, h] = eight::<false, SHORT>(d, 64, 1);
    if HALF {
        return [
            shifted_7(a, a),
            shifted_7(b, b),
            shifted_7(c, c),
            shifted_7(d0, d0),
            shifted_7(e, e),
            shifted_7(f, f),
            shifted_7(g, g),
            shifted_7(h, h),
        ];
    }
    let [a1, b1, c1, d1, e1, f1, g1, h1] = eight::<true, SHORT>(d, 64, 1);
    [
        shifted_7(a, a1),
        shifted_7(b, b1),
        shifted_7(c, c1),
        shifted_7(d0, d1),
        shifted_7(e, e1),
        shifted_7(f, f1),
        shifted_7(g, g1),
        shifted_7(h, h1),
    ]
}

/// Eight rows as eight columns.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn turned(r: [W; 8]) -> [W; 8] {
    let [a, b] = [mixed_ones(r[0], r[1]), mixed_ones(r[2], r[3])];
    let [c, d] = [mixed_ones(r[4], r[5]), mixed_ones(r[6], r[7])];
    let [ab, ab_high] = [mixed_twos(a[0], b[0]), mixed_twos(a[1], b[1])];
    let [cd, cd_high] = [mixed_twos(c[0], d[0]), mixed_twos(c[1], d[1])];
    let [v0, v1] = mixed_fours(ab[0], cd[0]);
    let [v2, v3] = mixed_fours(ab[1], cd[1]);
    let [v4, v5] = mixed_fours(ab_high[0], cd_high[0]);
    let [v6, v7] = mixed_fours(ab_high[1], cd_high[1]);
    [v0, v1, v2, v3, v4, v5, v6, v7]
}

/// The first four numbers of four rows as the first four of four columns.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn turned_four([a, b, c, d]: [W; 4]) -> [W; 4] {
    let [ab, cd] = [mixed_ones(a, b)[0], mixed_ones(c, d)[0]];
    let [low, high] = mixed_twos(ab, cd);
    let zero = words(0);
    [
        low,
        mixed_fours(low, zero)[1],
        high,
        mixed_fours(high, zero)[1],
    ]
}

/// [`super::inverse`] of the whole block.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn inverse_8x8(block: &mut Block) {
    let (rows, _) = block.as_chunks_mut::<8>();
    let Some(rows) = rows.first_chunk_mut::<8>() else {
        return;
    };
    let d = rows.each_ref().map(|r| load_words(r));
    let above = or(or(d[0], d[1]), or(d[2], d[3]));
    let below = or(or(d[4], d[5]), or(d[6], d[7]));
    let right = mixed_fours(or(above, below), words(0))[1];
    let columns = turned(d);
    let out = match (any(below), any(right)) {
        (false, false) => second_eight::<false, true>(&turned(first_eight::<true, true>(&columns))),
        (false, true) => second_eight::<false, true>(&turned(first_eight::<true, false>(&columns))),
        (true, false) => {
            second_eight::<false, false>(&turned(first_eight::<false, true>(&columns)))
        }
        (true, true) => {
            second_eight::<false, false>(&turned(first_eight::<false, false>(&columns)))
        }
    };
    for (row, v) in rows.iter_mut().zip(out) {
        store_words(row, v);
    }
}

/// [`super::inverse`] of the four rows from row `y`.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn inverse_8x4(block: &mut Block, y: usize) {
    let (rows, _) = block.as_chunks_mut::<8>();
    let Some(rows) = rows.get_mut(y..).and_then(|r| r.first_chunk_mut::<4>()) else {
        return;
    };
    let zero = words(0);
    let [a, b, c, d] = rows.each_ref().map(|r| load_words(r));
    let columns = turned([a, b, c, d, zero, zero, zero, zero]);
    let [a, b, c, d, ..] = turned(first_eight::<true, false>(&columns));
    let d = [a, b, c, d];
    let (low, high) = (four::<false>(&d, 64), four::<true>(&d, 64));
    for (row, (low, high)) in rows.iter_mut().zip(low.into_iter().zip(high)) {
        store_words(row, shifted_7(low, high));
    }
}

/// The four numbers of `row` from its number `x`, 0 or 4, on.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn load_half(row: &[i16; 8], x: usize) -> W {
    let [a, b, c, d, e, f, g, h] = *row;
    load_four(&if x == 0 { [a, b, c, d] } else { [e, f, g, h] })
}

/// Writes the first four of `v` there.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn store_half(row: &mut [i16; 8], x: usize, v: W) {
    if let Some(four) = row.as_chunks_mut::<4>().0.get_mut(x / 4) {
        store_four(four, v);
    }
}

/// [`super::inverse`] of the four columns from column `x`.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn inverse_4x8(block: &mut Block, x: usize) {
    let (rows, _) = block.as_chunks_mut::<8>();
    let Some(rows) = rows.first_chunk_mut::<8>() else {
        return;
    };
    let d = rows.each_ref().map(|r| load_half(r, x));
    let [a, b, c, d, ..] = turned(d);
    let d = [a, b, c, d];
    let ([a, b, c, d], [a1, b1, c1, d1]) = (four::<false>(&d, 4), four::<true>(&d, 4));
    let zero = words(0);
    let rows_out = turned([
        eighths(a, a1),
        eighths(b, b1),
        eighths(c, c1),
        eighths(d, d1),
        zero,
        zero,
        zero,
        zero,
    ]);
    for (row, v) in rows.iter_mut().zip(second_eight::<true, false>(&rows_out)) {
        store_half(row, x, v);
    }
}

/// [`super::inverse`] of the four columns from column `x` of the four rows from row `y`.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn inverse_4x4(block: &mut Block, x: usize, y: usize) {
    let (rows, _) = block.as_chunks_mut::<8>();
    let Some(rows) = rows.get_mut(y..).and_then(|r| r.first_chunk_mut::<4>()) else {
        return;
    };
    let d = turned_four(rows.each_ref().map(|r| load_half(r, x)));
    let first = four::<false>(&d, 4).map(|v| eighths(v, v));
    let second = four::<false>(&turned_four(first), 64);
    for (row, v) in rows.iter_mut().zip(second) {
        store_half(row, x, shifted_7(v, v));
    }
}

/// [`super::put`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn put(plane: &mut [u8], at: usize, pitch: usize, block: &Block, bias: i16) {
    let Some(mut to) = Window::<_, 8>::new(plane, at, pitch, 8) else {
        return;
    };
    let bias = words(bias);
    for (i, two) in block.as_chunks::<16>().0.iter().enumerate() {
        let (rows, _) = two.as_chunks::<8>();
        let [a, b] = rows else { return };
        let both = held(
            plus_held(load_words(a), bias),
            plus_held(load_words(b), bias),
        );
        to.put(2 * i, 0, bytes8(both));
        to.put(2 * i + 1, 0, bytes8_high(both));
    }
}

/// [`super::add`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn add(plane: &mut [u8], at: usize, pitch: usize, block: &Block) {
    let Some(mut to) = Window::<_, 8>::new(plane, at, pitch, 8) else {
        return;
    };
    for (i, two) in block.as_chunks::<16>().0.iter().enumerate() {
        let (rows, _) = two.as_chunks::<8>();
        let [a, b] = rows else { return };
        let (above, below) = (wide(load8(to.row(2 * i))), wide(load8(to.row(2 * i + 1))));
        let both = held(
            plus_held(load_words(a), above),
            plus_held(load_words(b), below),
        );
        to.put(2 * i, 0, bytes8(both));
        to.put(2 * i + 1, 0, bytes8_high(both));
    }
}
