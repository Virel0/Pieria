//! The forward transform and the quantiser with NEON, eight columns at a time: each line times
//! one number of a basis function, added up, the functions' symmetry halving the lines left
//! again and again, which leaves the exact sums the matrix has. Along a block's lines, eight of
//! them turned into columns go the same way.

use std::arch::aarch64::{
    int16x4_t, int16x8_t, int32x4_t, uint16x8_t, uint32x4_t, vabsq_s16, vaddl_high_s16, vaddl_s16,
    vaddlvq_u16, vaddq_s16, vaddq_s32, vaddvq_s32, vandq_s16, vbslq_s16, vcgtq_u16, vcltzq_s16,
    vdupq_n_s16, vdupq_n_s32, vdupq_n_u16, vdupq_n_u32, vget_low_s16, vget_low_u16, vld1_s16,
    vld1q_s16, vmaxq_u16, vmaxvq_u16, vmlal_high_lane_s16, vmlal_high_laneq_s16, vmlal_high_n_u16,
    vmlal_high_s16, vmlal_lane_s16, vmlal_laneq_s16, vmlal_n_u16, vmlal_s16, vnegq_s16, vorrq_s16,
    vqmovn_high_s32, vqmovn_s32, vreinterpretq_s16_u16, vreinterpretq_s32_u32,
    vreinterpretq_u16_s16, vrshlq_s32, vshlq_n_s32, vshlq_u32, vst1q_s16, vsubq_s16, vsubq_s32,
};

use super::turned;
use crate::transform::{Step, WIDE, along_line, forward_shifts};

/// The odd basis functions of `2 * M` points by the first `M` of their lines, in `P` parts of
/// `L` numbers.
#[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
const fn odd<const M: usize, const P: usize, const L: usize>() -> [[[i16; L]; P]; M] {
    let mut out = [[[0; L]; P]; M];
    let mut r = 0;
    while r < M {
        let mut i = 0;
        while i < M {
            out[r][i / L][i % L] = WIDE[(2 * r + 1) * 16 / M][i];
            i += 1;
        }
        r += 1;
    }
    out
}

static ODD_32: [[[i16; 8]; 2]; 16] = odd();
static ODD_16: [[[i16; 8]; 1]; 8] = odd();
static ODD_8: [[[i16; 4]; 1]; 4] = odd();
static ODD_4: [[[i16; 4]; 1]; 2] = odd();

/// How many lines there are to be before they are turned into columns together rather than taken
/// one by one.
const TOGETHER: usize = 3;

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn load(from: &[i16; 8]) -> int16x8_t {
    // SAFETY: the array holds the 8 numbers read.
    unsafe { vld1q_s16(from.as_ptr()) }
}

#[inline]
#[target_feature(enable = "neon")]
fn load_four(from: &[i16; 4]) -> int16x4_t {
    // SAFETY: the array holds the 4 numbers read.
    unsafe { vld1_s16(from.as_ptr()) }
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn store(v: int16x8_t, to: &mut [i16; 8]) {
    // SAFETY: the array takes the 8 numbers written.
    unsafe { vst1q_s16(to.as_mut_ptr(), v) };
}

/// Sums of 32 bits for eight columns.
pub(super) type Wide = [int32x4_t; 2];

/// Two registers of sums rounded by as many bits as `down` is below zero, or shifted up by as many
/// as it is above, into one, within 16 bits.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn rounded([low, high]: Wide, down: int32x4_t) -> int16x8_t {
    vqmovn_high_s32(vqmovn_s32(vrshlq_s32(low, down)), vrshlq_s32(high, down))
}

/// `sums` plus each of eight lines times one of the numbers `by`.
#[inline]
#[target_feature(enable = "neon")]
fn add_eight([mut low, mut high]: Wide, lines: &[int16x8_t; 8], by: int16x8_t) -> Wide {
    macro_rules! add {
        ($($k:literal)*) => {$(
            low = vmlal_laneq_s16::<$k>(low, vget_low_s16(lines[$k]), by);
            high = vmlal_high_laneq_s16::<$k>(high, lines[$k], by);
        )*};
    }
    add!(0 1 2 3 4 5 6 7);
    [low, high]
}

/// The same of four lines.
#[inline]
#[target_feature(enable = "neon")]
fn add_four([mut low, mut high]: Wide, lines: &[int16x8_t; 4], by: int16x4_t) -> Wide {
    macro_rules! add {
        ($($k:literal)*) => {$(
            low = vmlal_lane_s16::<$k>(low, vget_low_s16(lines[$k]), by);
            high = vmlal_high_lane_s16::<$k>(high, lines[$k], by);
        )*};
    }
    add!(0 1 2 3);
    [low, high]
}

/// The sums of the outer lines of `lines` and the ones within them, and their differences.
#[inline]
#[target_feature(enable = "neon")]
fn fold<const N: usize, const H: usize>(lines: &[int16x8_t; N]) -> [[int16x8_t; H]; 2] {
    let mut out = [[vdupq_n_s16(0); H]; 2];
    let [sums, differences] = &mut out;
    let pairs = lines.iter().zip(lines.iter().rev());
    for ((s, d), (&a, &b)) in sums.iter_mut().zip(differences).zip(pairs) {
        (*s, *d) = (vaddq_s16(a, b), vsubq_s16(a, b));
    }
    out
}

/// Results `first`, `first + step` and so on of `out`: the sums of the products of eight lines
/// or sixteen with the numbers of `table`.
#[inline]
#[target_feature(enable = "neon")]
fn products<const M: usize, const P: usize>(
    lines: &[int16x8_t; M],
    table: &[[[i16; 8]; P]; M],
    down: int32x4_t,
    (first, step): (usize, usize),
    out: &mut [int16x8_t; 32],
) {
    for (to, function) in out.iter_mut().skip(first).step_by(step).zip(table) {
        let mut sums = [vdupq_n_s32(0); 2];
        for (lines, by) in lines.as_chunks::<8>().0.iter().zip(function) {
            sums = add_eight(sums, lines, load(by));
        }
        *to = rounded(sums, down);
    }
}

/// Every `step`th result from the first on of four lines, the last fold's: the even ones are 64
/// times sums, which are added up in 32 bits.
#[inline]
#[target_feature(enable = "neon")]
fn four(lines: &[int16x8_t; 4], down: int32x4_t, step: usize, out: &mut [int16x8_t; 32]) {
    let [a, b, c, d] = *lines;
    let both = |a, b| {
        [
            vaddl_s16(vget_low_s16(a), vget_low_s16(b)),
            vaddl_high_s16(a, b),
        ]
    };
    let (outer, inner) = (both(a, d), both(b, c));
    let ([a, b], [c, d]) = (outer, inner);
    let sum = [vaddq_s32(a, c), vaddq_s32(b, d)].map(|v| vshlq_n_s32::<6>(v));
    let difference = [vsubq_s32(a, c), vsubq_s32(b, d)].map(|v| vshlq_n_s32::<6>(v));
    let [first, third] = ODD_4.each_ref().map(|[by]| {
        let zero = [vdupq_n_s32(0); 2];
        // The function's other half, backwards and less than nothing.
        let [p, q, ..] = *by;
        add_four(zero, lines, load_four(&[p, q, -q, -p]))
    });
    let all = [sum, first, difference, third];
    for (to, sums) in out.iter_mut().step_by(step).zip(all) {
        *to = rounded(sums, down);
    }
}

/// Eight columns of `N` numbers through the forward transform. The magnitudes are at most
/// `32768 * 4 / N`, so that sums of as many as are folded together fit 16 bits.
#[inline]
#[target_feature(enable = "neon")]
fn columns<const N: usize>(lines: &[int16x8_t; N], shift: u32, out: &mut [int16x8_t; 32]) {
    let down = vdupq_n_s32(-(shift as i32));
    let mut eight = [vdupq_n_s16(0); 8];
    // How far apart the results of the part left are.
    let mut step = 1;
    if N == 32 {
        let [sums, differences] = fold::<N, 16>(lines);
        products(&differences, &ODD_32, down, (1, 2), out);
        let [sums, differences] = fold::<16, 8>(&sums);
        products(&differences, &ODD_16, down, (2, 4), out);
        (eight, step) = (sums, 4);
    } else if N == 16 {
        let [sums, differences] = fold::<N, 8>(lines);
        products(&differences, &ODD_16, down, (1, 2), out);
        (eight, step) = (sums, 2);
    } else if let Some(lines) = lines.first_chunk::<8>() {
        eight = *lines;
    }
    let [sums, differences] = fold::<8, 4>(&eight);
    for (to, [by]) in out.iter_mut().skip(step).step_by(2 * step).zip(&ODD_8) {
        let zero = [vdupq_n_s32(0); 2];
        *to = rounded(add_four(zero, &differences, load_four(by)), down);
    }
    four(&sums, down, 2 * step, out);
}

/// A quantiser's [`Step`] in registers.
struct Rounding {
    /// The largest magnitude that comes to no level.
    under: uint16x8_t,
    scale: u16,
    add: uint32x4_t,
    down: int32x4_t,
}

impl Rounding {
    #[inline]
    #[target_feature(enable = "neon")]
    fn new(step: &Step) -> Self {
        Self {
            under: vdupq_n_u16((step.least() - 1).min(0xFFFF) as u16),
            scale: step.scale as u16,
            add: vdupq_n_u32(step.add),
            down: vdupq_n_s32(-(step.bits as i32)),
        }
    }
}

/// The levels of eight coefficients.
#[inline]
#[target_feature(enable = "neon")]
fn quantised(v: int16x8_t, rounding: &Rounding) -> int16x8_t {
    let magnitude = vreinterpretq_u16_s16(vabsq_s16(v));
    let level = |product| vreinterpretq_s32_u32(vshlq_u32(product, rounding.down));
    let low = vmlal_n_u16(rounding.add, vget_low_u16(magnitude), rounding.scale);
    let high = vmlal_high_n_u16(rounding.add, magnitude, rounding.scale);
    let levels = vqmovn_high_s32(vqmovn_s32(level(low)), level(high));
    // A coefficient under the least stays none also where levels are the coefficients.
    let there = vreinterpretq_s16_u16(vcgtq_u16(magnitude, rounding.under));
    let signed = vbslq_s16(vcltzq_s16(v), vnegq_s16(levels), levels);
    vandq_s16(signed, there)
}

/// Whether any number of `v` isn't zero.
#[inline]
#[target_feature(enable = "neon")]
fn any(v: int16x8_t) -> bool {
    vmaxvq_u16(vreinterpretq_u16_s16(v)) != 0
}

/// The sum of the squares of a residual, as `u32` holds it.
#[inline]
#[target_feature(enable = "neon")]
fn energy(block: &[[i16; 8]]) -> u32 {
    let [mut low, mut high] = [vdupq_n_s32(0); 2];
    for eight in block {
        let v = load(eight);
        low = vmlal_s16(low, vget_low_s16(v), vget_low_s16(v));
        high = vmlal_high_s16(high, v, v);
    }
    vaddvq_s32(vaddq_s32(low, high)) as u32
}

/// The forward transform of the residual `block` of `depth` bits, `N` lines of `N` from 8 up, in
/// its place; or, with `step`, its levels, and whether there are any: if not, `block` holds
/// nothing of use. What `step` says can't come to a level isn't worked out.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn forward<const N: usize>(
    depth: u32,
    step: Option<&Step>,
    block: &mut [i16],
    between: &mut [i16],
) -> bool {
    let shifts = forward_shifts(N, depth);
    let limits = step.map(|step| step.limits::<N>(depth));
    let zero = vdupq_n_s16(0);
    let across = N / 8;
    let whole = block.as_chunks_mut::<8>().0.get_mut(..N * across);
    let (Some(block), between) = (whole, between.as_chunks_mut::<8>().0) else {
        return false;
    };
    if limits.is_some_and(|limits| u64::from(energy(block)) <= limits.block) {
        return false;
    }
    let mut out = [zero; 32];
    for x in 0..across {
        let mut lines = [zero; N];
        for (to, from) in lines.iter_mut().zip(block.iter().skip(x).step_by(across)) {
            *to = load(from);
        }
        columns(&lines, shifts[0], &mut out);
        let to = between.iter_mut().skip(x).step_by(across);
        for (to, &v) in to.zip(&out).take(N) {
            store(v, to);
        }
    }
    // The lines that can hold levels; the rest are zeros.
    let (mut held, mut count) = ([0u8; 32], 0);
    let lines = between
        .chunks_exact(across)
        .zip(block.chunks_exact_mut(across));
    for (y, (from, to)) in lines.enumerate().take(N) {
        let magnitudes = || {
            let eights = from.iter();
            let sum = |eight| vaddlvq_u16(vreinterpretq_u16_s16(vabsq_s16(load(eight))));
            eights.map(sum).sum::<u32>()
        };
        if limits.is_some_and(|limits| magnitudes() <= limits.line) {
            to.fill([0; 8]);
        } else if let Some(slot) = held.get_mut(count) {
            *slot = y as u8;
            count += 1;
        }
    }
    let rounding = step.map(|step| Rounding::new(step));
    let mut there = zero;
    for held in held.get(..count).unwrap_or_default().chunks(8) {
        let these = along::<N>(held, shifts[1], rounding.as_ref(), between, block);
        there = vorrq_s16(there, these);
    }
    any(there)
}

/// The lines `held` of `between`, up to eight, through the forward transform, and the
/// quantiser if there is one, into those of `block`. Gives a register that is all zeros if
/// they are.
#[inline]
#[target_feature(enable = "neon")]
fn along<const N: usize>(
    held: &[u8],
    shift: u32,
    rounding: Option<&Rounding>,
    between: &[[i16; 8]],
    block: &mut [[i16; 8]],
) -> int16x8_t {
    let zero = vdupq_n_s16(0);
    let across = N / 8;
    let finish = |v| rounding.map_or(v, |rounding| quantised(v, rounding));
    let place = |y: u8| usize::from(y) * across..(usize::from(y) + 1) * across;
    let mut there = zero;
    // The largest magnitude: the sums of as many numbers as are folded together may pass 16
    // bits.
    let mut most = vdupq_n_u16(0);
    let mut lines = [zero; N];
    if held.len() >= TOGETHER {
        for (x, to) in lines.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let mut eight = [zero; 8];
            for (to, &y) in eight.iter_mut().zip(held) {
                let from = between.get(usize::from(y) * across + x);
                *to = from.map_or(zero, |from| load(from));
                most = vmaxq_u16(most, vreinterpretq_u16_s16(vabsq_s16(*to)));
            }
            *to = turned(eight);
        }
    }
    if held.len() < TOGETHER || usize::from(vmaxvq_u16(most)) >= (1 << 17) / N {
        for &y in held {
            if let (Some(from), Some(to)) = (between.get(place(y)), block.get_mut(place(y))) {
                let from = from.as_flattened().first_chunk::<N>();
                if let (Some(from), Some(to)) = (from, to.as_flattened_mut().first_chunk_mut()) {
                    along_line(shift, from, to);
                }
                for to in to {
                    let v = finish(load(to));
                    store(v, to);
                    there = vorrq_s16(there, v);
                }
            }
        }
        return there;
    }
    let mut out = [zero; 32];
    columns(&lines, shift, &mut out);
    for (x, eight) in out.as_chunks::<8>().0.iter().enumerate().take(across) {
        let eight = turned(eight.map(finish));
        for (v, &y) in eight.into_iter().zip(held) {
            if let Some(to) = block.get_mut(usize::from(y) * across + x) {
                store(v, to);
            }
            there = vorrq_s16(there, v);
        }
    }
    there
}
