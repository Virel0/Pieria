//! The way back with NEON: scaling levels, and the inverse transform.
//!
//! The transform takes eight columns at a time: what the even lines come to and
//! what the odd ones do are worked out apart, for half the results each, the even lines' the
//! same way again down to a single line, which leaves the exact sums the matrix has. Only the
//! columns and lines that hold coefficients count.

use std::arch::aarch64::{
    int16x4_t, int16x8_t, int32x4_t, vaddq_s32, vceqzq_s16, vcombine_s16, vdupq_n_s16, vdupq_n_s32,
    vget_high_s16, vget_lane_u64, vget_low_s16, vmaxvq_u16, vmlal_high_laneq_s16, vmlal_laneq_s16,
    vmlal_n_s16, vmlsl_n_s16, vmovn_u16, vmull_high_n_s16, vmull_n_s16, vmvnq_u16, vorrq_s16,
    vqmovn_s32, vreinterpret_s16_s32, vreinterpret_s32_s16, vreinterpret_u64_u8,
    vreinterpretq_u16_s16, vrshlq_s32, vshll_high_n_s16, vshll_n_s16, vsubq_s32, vtrn1_s16,
    vtrn1_s32, vtrn2_s16, vtrn2_s32,
};

use super::transform::{Wide, load, rounded, store};
use super::turned;
use crate::transform::{Scale, WIDE};

/// For each of the first `M` results of `2 * M` points, the numbers its odd lines are
/// multiplied by, in `P` parts of eight, those past the last line zeros.
type Numbers<const M: usize, const P: usize> = [[[i16; 8]; P]; M];

#[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
const fn numbers<const M: usize, const P: usize>() -> Numbers<M, P> {
    let mut out = [[[0; 8]; P]; M];
    let mut y = 0;
    while y < M {
        let mut k = 0;
        while k < M {
            out[y][k / 8][k % 8] = WIDE[(2 * k + 1) * 16 / M][y];
            k += 1;
        }
        y += 1;
    }
    out
}

static ODD_32: Numbers<16, 2> = numbers();
static ODD_16: Numbers<8, 1> = numbers();
static ODD_8: Numbers<4, 1> = numbers();
static ODD_4: Numbers<2, 1> = numbers();
static ODD_2: Numbers<1, 1> = numbers();

/// The sums of the products of the lines `first`, three times that, five times that and so on,
/// as far as they are before line `used`, with the numbers `by`.
#[inline]
#[target_feature(enable = "neon")]
fn odd<const L: usize>(
    lines: &[int16x8_t; L],
    (first, used): (usize, usize),
    by: &[[i16; 8]],
) -> Wide {
    let [mut low, mut high] = [vdupq_n_s32(0); 2];
    for (part, by) in by.iter().enumerate() {
        let by = load(by);
        macro_rules! add {
            ($($k:literal)*) => {$(
                let place = first * (2 * (8 * part + $k) + 1);
                if place < used && let Some(&line) = lines.get(place) {
                    low = vmlal_laneq_s16::<$k>(low, vget_low_s16(line), by);
                    high = vmlal_high_laneq_s16::<$k>(high, line, by);
                }
            )*};
        }
        add!(0 1 2 3 4 5 6 7);
    }
    [low, high]
}

/// `N` results from the `H`, half as many, that the even lines come to, `even`, and the
/// [`odd`] lines: their sums, and backwards their differences.
#[inline]
#[target_feature(enable = "neon")]
fn unfold<const H: usize, const N: usize, const P: usize, const L: usize>(
    even: &[Wide; H],
    lines: &[int16x8_t; L],
    places: (usize, usize),
    numbers: &Numbers<H, P>,
) -> [Wide; N] {
    let mut out = [[vdupq_n_s32(0); 2]; N];
    let (sums, differences) = out.split_at_mut(H);
    let to = sums.iter_mut().zip(differences.iter_mut().rev());
    for ((sum, difference), (e, by)) in to.zip(even.iter().zip(numbers)) {
        let o = odd(lines, places, by);
        *sum = [vaddq_s32(e[0], o[0]), vaddq_s32(e[1], o[1])];
        *difference = [vsubq_s32(e[0], o[0]), vsubq_s32(e[1], o[1])];
    }
    out
}

/// The same for the last results there are, rounded.
#[inline]
#[target_feature(enable = "neon")]
fn finish<const H: usize, const N: usize, const P: usize>(
    even: &[Wide; H],
    (lines, used): (&[int16x8_t; N], usize),
    numbers: &Numbers<H, P>,
    down: int32x4_t,
    out: &mut [int16x8_t; N],
) {
    let (sums, differences) = out.split_at_mut(H);
    let to = sums.iter_mut().zip(differences.iter_mut().rev());
    for ((sum, difference), (e, by)) in to.zip(even.iter().zip(numbers)) {
        let o = odd(lines, (1, used), by);
        *sum = rounded([vaddq_s32(e[0], o[0]), vaddq_s32(e[1], o[1])], down);
        *difference = rounded([vsubq_s32(e[0], o[0]), vsubq_s32(e[1], o[1])], down);
    }
}

/// Eight columns of `N` numbers, zeros from line `USED` on, through the inverse transform.
#[target_feature(enable = "neon")]
fn columns<const N: usize, const USED: usize>(
    lines: &[int16x8_t; N],
    down: int32x4_t,
    out: &mut [int16x8_t; N],
) {
    // The matrix's first line is 64 all along.
    let line = lines.first().copied().unwrap_or(vdupq_n_s16(0));
    let one = [[
        vshll_n_s16::<6>(vget_low_s16(line)),
        vshll_high_n_s16::<6>(line),
    ]];
    let two: [Wide; 2] = unfold(&one, lines, (N / 2, USED), &ODD_2);
    let four: [Wide; 4] = unfold(&two, lines, (N / 4, USED), &ODD_4);
    if N == 8 {
        return finish(&four, (lines, USED), &ODD_8, down, out);
    }
    let eight: [Wide; 8] = unfold(&four, lines, (N / 8, USED), &ODD_8);
    if N == 16 {
        return finish(&eight, (lines, USED), &ODD_16, down, out);
    }
    let sixteen: [Wide; 16] = unfold(&eight, lines, (N / 16, USED), &ODD_16);
    finish(&sixteen, (lines, USED), &ODD_32, down, out);
}

/// [`columns`] for as many lines as `used` says, or somewhat more.
#[inline]
#[target_feature(enable = "neon")]
fn columns_of<const N: usize>(
    lines: &[int16x8_t; N],
    used: usize,
    down: int32x4_t,
    out: &mut [int16x8_t; N],
) {
    match used.min(N) {
        0..=1 => columns::<N, 1>(lines, down, out),
        2 => columns::<N, 2>(lines, down, out),
        3..=4 => columns::<N, 4>(lines, down, out),
        5..=8 => columns::<N, 8>(lines, down, out),
        9..=16 => columns::<N, 16>(lines, down, out),
        _ => columns::<N, 32>(lines, down, out),
    }
}

/// How many lines of `block` hold coefficients, and how many columns, up to their last ones.
/// The lines are looked through from the last on, as most blocks end in zeros.
#[inline]
#[target_feature(enable = "neon")]
fn used<const N: usize>(block: &[[i16; 8]]) -> [usize; 2] {
    let zero = vdupq_n_s16(0);
    let mut lines = block.chunks_exact(N / 8).take(N);
    let last = lines.rposition(|line| {
        let any = line.iter().fold(zero, |any, v| vorrq_s16(any, load(v)));
        vmaxvq_u16(vreinterpretq_u16_s16(any)) != 0
    });
    let high = last.map_or(0, |last| last + 1);
    let mut columns = [zero; 4];
    for line in block.chunks_exact(N / 8).take(high) {
        for (all, eight) in columns.iter_mut().zip(line) {
            *all = vorrq_s16(*all, load(eight));
        }
    }
    let wide = columns.iter().enumerate().rev().find_map(|(x, &all)| {
        // A byte for each column, ones where it holds something.
        let held = vmovn_u16(vmvnq_u16(vceqzq_s16(all)));
        let held = vget_lane_u64::<0>(vreinterpret_u64_u8(held));
        (held != 0).then(|| 8 * x + 8 - held.leading_zeros() as usize / 8)
    });
    [high, wide.unwrap_or(0)]
}

/// The inverse transform of the coefficients `block`, `N` lines of `N` from 8 up, to a residual
/// of `depth` bits in their place.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn inverse<const N: usize>(depth: u32, block: &mut [i16], between: &mut [i16]) {
    let zero = vdupq_n_s16(0);
    let across = N / 8;
    let (block, between) = (block.as_chunks_mut::<8>().0, between.as_chunks_mut::<8>().0);
    let [high, wide] = used::<N>(block);
    if high <= 1 && wide <= 1 {
        // The mean alone: one value everywhere.
        let mean = block.first().map_or(0, |line| i32::from(line[0]));
        let first = (64 * mean + 64) >> 7;
        let value = (64 * first + (1 << (19 - depth))) >> (20 - depth);
        let value = vdupq_n_s16(value.clamp(-32768, 32767) as i16);
        for to in block.iter_mut().take(N * across) {
            store(value, to);
        }
        return;
    }
    let (mut lines, mut out) = ([zero; N], [zero; N]);
    let down = vdupq_n_s32(-7);
    // Eight lines of the block after the first pass are `N` of `between`, turned into columns.
    for x in 0..wide.div_ceil(8) {
        let from = block.iter().skip(x).step_by(across);
        for (to, from) in lines.iter_mut().zip(from).take(high) {
            *to = load(from);
        }
        columns_of::<N>(&lines, high, down, &mut out);
        let bands = between.as_chunks_mut::<N>().0.iter_mut();
        for (band, eight) in bands.zip(out.as_chunks::<8>().0).take(across) {
            for (to, v) in band.iter_mut().skip(8 * x).zip(turned(*eight)) {
                store(v, to);
            }
        }
    }
    let mut lines = [zero; N];
    let down = vdupq_n_s32(depth as i32 - 20);
    let bands = between.as_chunks::<N>().0.iter();
    for (from, to) in bands.zip(block.as_chunks_mut::<N>().0).take(across) {
        for (to, from) in lines.iter_mut().zip(from).take(wide.next_multiple_of(8)) {
            *to = load(from);
        }
        columns_of::<N>(&lines, wide, down, &mut out);
        for (x, eight) in out.as_chunks::<8>().0.iter().enumerate().take(across) {
            let to = to.iter_mut().skip(x).step_by(across);
            for (to, v) in to.zip(turned(*eight)) {
                store(v, to);
            }
        }
    }
}

/// [`inverse`] of a block of 4x4.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn inverse_4(depth: u32, block: &mut [i16; 16]) {
    let [first, second] = block.as_chunks_mut::<8>().0 else {
        return;
    };
    let (a, b) = (load(first), load(second));
    let mut lines = [
        vget_low_s16(a),
        vget_high_s16(a),
        vget_low_s16(b),
        vget_high_s16(b),
    ];
    for down in [-7, depth as i32 - 20] {
        lines = four(lines, vdupq_n_s32(down));
    }
    let [a, b, c, d] = lines;
    store(vcombine_s16(a, b), first);
    store(vcombine_s16(c, d), second);
}

/// Four columns of four numbers through the inverse transform, and turned into lines.
#[inline]
#[target_feature(enable = "neon")]
fn four([a, b, c, d]: [int16x4_t; 4], down: int32x4_t) -> [int16x4_t; 4] {
    let [[p, q, ..], ..] = ODD_4.as_flattened() else {
        return [a, b, c, d];
    };
    let first = vshll_n_s16::<6>(a);
    let even = [vmlal_n_s16(first, c, 64), vmlsl_n_s16(first, c, 64)];
    let odd = [
        vmlal_n_s16(vmull_n_s16(b, *p), d, *q),
        vmlsl_n_s16(vmull_n_s16(b, *q), d, *p),
    ];
    let narrow = |v| vqmovn_s32(vrshlq_s32(v, down));
    let [a, b, c, d] = [
        vaddq_s32(even[0], odd[0]),
        vaddq_s32(even[1], odd[1]),
        vsubq_s32(even[1], odd[1]),
        vsubq_s32(even[0], odd[0]),
    ]
    .map(narrow);
    let pairs = |a, b| {
        let (first, second) = (vtrn1_s16(a, b), vtrn2_s16(a, b));
        (vreinterpret_s32_s16(first), vreinterpret_s32_s16(second))
    };
    let ((a, b), (c, d)) = (pairs(a, b), pairs(c, d));
    [
        vtrn1_s32(a, c),
        vtrn1_s32(b, d),
        vtrn2_s32(a, c),
        vtrn2_s32(b, d),
    ]
    .map(|v| vreinterpret_s16_s32(v))
}

/// [`Scale::twin`] on aarch64, of whole eights.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn scale(scale: &Scale, block: &mut [i16]) {
    let by = scale.by as i16;
    // One of the two is 0, and a shift below zero goes down and rounds.
    let shift = vdupq_n_s32(scale.up as i32 - scale.down as i32);
    for eight in block.as_chunks_mut::<8>().0 {
        let v = load(eight);
        let products = [vmull_n_s16(vget_low_s16(v), by), vmull_high_n_s16(v, by)];
        store(rounded(products, shift), eight);
    }
}
