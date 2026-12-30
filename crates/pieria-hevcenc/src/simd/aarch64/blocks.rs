//! Sums over blocks of samples with NEON: how far a prediction is from what it predicts.

use std::arch::aarch64::{
    uint16x8_t, uint32x4_t, vabal_u8, vabaq_u16, vabdq_u8, vaddlvq_u32, vaddq_s32, vaddq_u32,
    vaddvq_u32, vdupq_n_s16, vdupq_n_s32, vdupq_n_u16, vget_low_s16, vld1_u8, vld1q_u8, vld1q_u16,
    vmlal_high_s16, vmlal_s16, vmovl_u8, vpadalq_u8, vpaddlq_u16, vreinterpretq_s16_u16,
    vreinterpretq_u32_s32, vrhaddq_u16, vsubq_u16,
};

use super::sum_of;
use crate::pixels::Lines;
use crate::simd::rows::Rows;

/// Eight samples of two bytes.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn words(from: &[u16; 8]) -> uint16x8_t {
    // SAFETY: the array holds the 8 numbers read.
    unsafe { vld1q_u16(from.as_ptr()) }
}

/// Eight bytes as 16-bit numbers.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn bytes(from: &[u8; 8]) -> uint16x8_t {
    // SAFETY: the array holds the 8 bytes read.
    vmovl_u8(unsafe { vld1_u8(from.as_ptr()) })
}

/// [`crate::pixels::left_twin`], for samples that `sample` widens.
#[target_feature(enable = "neon")]
pub(super) fn left<S: Copy>(
    source: Lines<'_, S>,
    means: [Lines<'_, u16>; 2],
    n: usize,
    sample: impl Fn(&[S; 8]) -> uint16x8_t,
) -> [u32; 2] {
    match n {
        16 => left_by::<S, 16>(source, means, n, sample),
        32 => left_by::<S, 32>(source, means, n, sample),
        64 => left_by::<S, 64>(source, means, n, sample),
        _ => left_by::<S, 8>(source, means, n, sample),
    }
}

/// The same by bands of eight rows of `W` samples.
#[inline]
#[target_feature(enable = "neon")]
fn left_by<S: Copy, const W: usize>(
    source: Lines<'_, S>,
    [a, b]: [Lines<'_, u16>; 2],
    n: usize,
    sample: impl Fn(&[S; 8]) -> uint16x8_t,
) -> [u32; 2] {
    let one = a.same(b);
    let (mut sum, mut most) = (0, 0);
    for y in (0..n).step_by(8) {
        for x in (0..n).step_by(W) {
            let rows = (
                Rows::<_, W, 8>::of(source, [x, y]),
                Rows::<_, W, 8>::of(a, [x, y]),
                Rows::<_, W, 8>::of(b, [x, y]),
            );
            let (Some(source), Some(a), Some(b)) = rows else {
                continue;
            };
            for x in 0..W / 8 {
                let less = |k, mean| {
                    let source = source.row(k).as_chunks().0.get(x);
                    source.map_or(vdupq_n_s16(0), |source| {
                        vreinterpretq_s16_u16(vsubq_u16(sample(source), mean))
                    })
                };
                let mean = |rows: &Rows<'_, u16, W, 8>, k| {
                    let mean = rows.row(k).as_chunks().0.get(x);
                    mean.map_or(vdupq_n_u16(0), |mean| words(mean))
                };
                let part = if one {
                    sum_of(std::array::from_fn(|k| less(k, mean(&a, k))))
                } else {
                    sum_of(std::array::from_fn(|k| {
                        less(k, vrhaddq_u16(mean(&a, k), mean(&b, k)))
                    }))
                };
                sum += part;
                most = most.max(part);
            }
        }
    }
    [sum, most]
}

/// How many sums are kept side by side, so that no addition waits for the one before.
const SUMS: usize = 4;

/// [`crate::pixels::sad_twin`] of bytes, for blocks 8, 16, 32 or 64 across.
#[target_feature(enable = "neon")]
pub(super) fn sad(a: Lines<'_, u8>, b: Lines<'_, u8>, [n, high]: [usize; 2], most: u64) -> u32 {
    let sixteen = |sum, a: &[u8; 16], b: &[u8; 16]| {
        // SAFETY: the arrays hold the 16 bytes read.
        let [a, b] = [a, b].map(|v| unsafe { vld1q_u8(v.as_ptr()) });
        vpadalq_u8(sum, vabdq_u8(a, b))
    };
    match n {
        8 => sad_by::<_, 8, 8>(a, b, high, most, |sum, a, b| {
            // SAFETY: the arrays hold the 8 bytes read.
            let [a, b] = [a, b].map(|v| unsafe { vld1_u8(v.as_ptr()) });
            vabal_u8(sum, a, b)
        }),
        16 => sad_by::<_, 16, 16>(a, b, high, most, sixteen),
        32 => sad_by::<_, 32, 16>(a, b, high, most, sixteen),
        _ => sad_by::<_, 64, 16>(a, b, high, most, sixteen),
    }
}

/// [`crate::pixels::sad_twin`] of samples of up to 10 bits, likewise.
#[target_feature(enable = "neon")]
pub(super) fn sad_deep(
    a: Lines<'_, u16>,
    b: Lines<'_, u16>,
    [n, high]: [usize; 2],
    most: u64,
) -> u32 {
    let eight = |sum, a: &[u16; 8], b: &[u16; 8]| vabaq_u16(sum, words(a), words(b));
    match n {
        8 => sad_by::<_, 8, 8>(a, b, high, most, eight),
        16 => sad_by::<_, 16, 8>(a, b, high, most, eight),
        32 => sad_by::<_, 32, 8>(a, b, high, most, eight),
        _ => sad_by::<_, 64, 8>(a, b, high, most, eight),
    }
}

/// The sum of the absolute differences of blocks `W` across, eight lines at a time until it is
/// past `most`: each `M` samples are added to a sum by `add`.
#[inline]
#[target_feature(enable = "neon")]
fn sad_by<S: Copy, const W: usize, const M: usize>(
    a: Lines<'_, S>,
    b: Lines<'_, S>,
    high: usize,
    most: u64,
    add: impl Fn(uint16x8_t, &[S; M], &[S; M]) -> uint16x8_t,
) -> u32 {
    let mut sum = 0;
    let mut y = 0;
    while y + 8 <= high {
        if let (Some(a), Some(b)) = (Rows::<_, W, 8>::of(a, [0, y]), Rows::of(b, [0, y])) {
            sum += rows_by(a, b, &add);
        }
        if u64::from(sum) > most {
            return sum;
        }
        y += 8;
    }
    for y in y..high {
        if let (Some(a), Some(b)) = (Rows::<_, W, 1>::of(a, [0, y]), Rows::of(b, [0, y])) {
            sum += rows_by(a, b, &add);
        }
    }
    sum
}

/// The sum over up to eight rows. At most sixteen differences of 10 bits, or thirty-two of
/// bytes, go to a lane of a sum, which 16 bits hold.
#[inline]
#[target_feature(enable = "neon")]
fn rows_by<S: Copy, const W: usize, const N: usize, const M: usize>(
    a: Rows<'_, S, W, N>,
    b: Rows<'_, S, W, N>,
    add: impl Fn(uint16x8_t, &[S; M], &[S; M]) -> uint16x8_t,
) -> u32 {
    let mut sums = [vdupq_n_u16(0); SUMS];
    for y in 0..N {
        let parts = a.row(y).as_chunks::<M>().0.iter();
        for (x, (a, b)) in parts.zip(b.row(y).as_chunks::<M>().0).enumerate() {
            if let Some(sum) = sums.get_mut((y * (W / M) + x) % SUMS) {
                *sum = add(*sum, a, b);
            }
        }
    }
    let wide = sums.map(|sum| vpaddlq_u16(sum));
    vaddvq_u32(total(wide))
}

/// The lanes of four sums added up.
#[inline]
#[target_feature(enable = "neon")]
fn total([a, b, c, d]: [uint32x4_t; SUMS]) -> uint32x4_t {
    vaddq_u32(vaddq_u32(a, b), vaddq_u32(c, d))
}

/// [`crate::pixels::squares_twin`] for blocks of 8, 16, 32 and 64, of samples that `sample`
/// widens.
#[target_feature(enable = "neon")]
pub(super) fn squares<S: Copy>(
    from: Lines<'_, S>,
    other: Lines<'_, u16>,
    n: usize,
    sample: impl Fn(&[S; 8]) -> uint16x8_t,
) -> u64 {
    match n {
        8 => squares_by::<S, 8>(from, other, sample),
        16 => squares_by::<S, 16>(from, other, sample),
        32 => squares_by::<S, 32>(from, other, sample),
        _ => squares_by::<S, 64>(from, other, sample),
    }
}

/// The same of blocks `N` across. Differences of 10 bits leave a block of 64 less than 2^30 in
/// a lane of all the sums together.
#[inline]
#[target_feature(enable = "neon")]
fn squares_by<S: Copy, const N: usize>(
    from: Lines<'_, S>,
    other: Lines<'_, u16>,
    sample: impl Fn(&[S; 8]) -> uint16x8_t,
) -> u64 {
    let rows = (
        Rows::<_, N, N>::of(from, [0; 2]),
        Rows::<_, N, N>::of(other, [0; 2]),
    );
    let (Some(from), Some(other)) = rows else {
        return 0;
    };
    let mut sums = [[vdupq_n_s32(0); 2]; SUMS];
    for y in 0..N {
        let eights = from.row(y).as_chunks::<8>().0.iter();
        for (x, (from, other)) in eights.zip(other.row(y).as_chunks::<8>().0).enumerate() {
            let d = vreinterpretq_s16_u16(vsubq_u16(sample(from), words(other)));
            if let Some([low, high]) = sums.get_mut(x % SUMS) {
                *low = vmlal_s16(*low, vget_low_s16(d), vget_low_s16(d));
                *high = vmlal_high_s16(*high, d, d);
            }
        }
    }
    let sums = sums.map(|[low, high]| vreinterpretq_u32_s32(vaddq_s32(low, high)));
    vaddlvq_u32(total(sums))
}
