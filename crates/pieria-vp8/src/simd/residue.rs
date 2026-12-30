//! The kernels of the inverse transform, written once over the instructions [`ops`](super::ops) names.

use super::ops::*;
use super::window::Window;

/// Four rows of numbers transformed column by column (14.4).
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn transformed([a, b, c, d]: [W; 4]) -> [W; 4] {
    let (sum, difference) = (plus(a, c), minus(a, c));
    // The sine's factor is past 16 bits with a sign, by the number itself.
    let by_sin_b = plus(b, times_high(b, -30068));
    let by_sin_d = plus(d, times_high(d, -30068));
    let odd = minus(by_sin_b, plus(d, times_high(d, 20091)));
    let even = plus(plus(b, times_high(b, 20091)), by_sin_d);
    [
        plus(sum, even),
        plus(difference, odd),
        minus(difference, odd),
        minus(sum, even),
    ]
}

/// The rows of two blocks side by side turned into their columns.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn transposed([r0, r1, r2, r3]: [W; 4]) -> [W; 4] {
    let [a0, b0] = mixed_ones(r0, r1);
    let [a1, b1] = mixed_ones(r2, r3);
    let [a01, a23] = mixed_twos(a0, a1);
    let [b01, b23] = mixed_twos(b0, b1);
    let [c0, c1] = mixed_fours(a01, b01);
    let [c2, c3] = mixed_fours(a23, b23);
    [c0, c1, c2, c3]
}

/// The inverse transforms of two blocks, their rows side by side.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn residues(a: &[i16; 16], b: &[i16; 16]) -> [W; 4] {
    let mut rows = [words(0); 4];
    let from = a.as_chunks().0.iter().zip(b.as_chunks().0);
    for (row, (a, b)) in rows.iter_mut().zip(from) {
        *row = load_fours(a, b);
    }
    let [c0, c1, c2, c3] = transposed(transformed(rows));
    let [c0, c1, c2, c3] = transformed([plus(c0, words(4)), c1, c2, c3]);
    transposed([eighth(c0), eighth(c1), eighth(c2), eighth(c3)])
}

/// [`super::add_two`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn add_two([a, b]: &[[i16; 16]; 2], plane: &mut [u8], at: usize, stride: usize) {
    if let Some(mut window) = Window::<_, 8>::new(plane, at, stride, 4) {
        for (i, row) in residues(a, b).into_iter().enumerate() {
            window.put(i, 0, bytes8(added(load8(window.row(i)), row)));
        }
    }
}

/// [`super::add_one`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn add_one(block: &[i16; 16], plane: &mut [u8], at: usize, stride: usize) {
    if let Some(mut window) = Window::<_, 4>::new(plane, at, stride, 4) {
        for (i, row) in residues(block, &[0; 16]).into_iter().enumerate() {
            let [a, b, c, d] = window.row(i);
            let line = added(load8([a, b, c, d, 0, 0, 0, 0]), row);
            window.put(i, 0, bytes4(line));
        }
    }
}

/// What the blocks of whose coefficients only the first, `firsts`, aren't 0 add to a line of their
/// samples, and what they take off it.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn levels(firsts: &[i16; 4]) -> [V; 2] {
    let r = eighth(plus(load_fours(firsts, firsts), words(4)));
    // One of the two is 0. Each byte four times over.
    let (up, down) = (held(r), held(minus(words(0), r)));
    let ([up, _], [down, _]) = (mixed(up, up), mixed(down, down));
    let ([up, _], [down, _]) = (mixed(up, up), mixed(down, down));
    [up, down]
}

/// [`super::add_firsts_4`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn add_firsts_4(firsts: &[i16; 4], plane: &mut [u8], at: usize, stride: usize) {
    if let Some(mut window) = Window::<_, 16>::new(plane, at, stride, 4) {
        let [up, down] = levels(firsts);
        for i in 0..4 {
            let line = plus_capped(load(window.row(i)), up);
            window.put(i, 0, bytes16(minus_capped(line, down)));
        }
    }
}

/// [`super::add_firsts_2`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn add_firsts_2([a, b]: &[i16; 2], plane: &mut [u8], at: usize, stride: usize) {
    if let Some(mut window) = Window::<_, 8>::new(plane, at, stride, 4) {
        let [up, down] = levels(&[*a, *b, 0, 0]);
        for i in 0..4 {
            let line = plus_capped(load8(window.row(i)), up);
            window.put(i, 0, bytes8(minus_capped(line, down)));
        }
    }
}
