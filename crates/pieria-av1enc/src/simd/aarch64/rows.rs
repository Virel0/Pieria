//! A block's sum of absolute differences with NEON, for the block sizes a search measures:
//! each row is a fixed number of registers of eight 16-bit samples, read from its plane's
//! row through one check a block ([`Held`]), and the sums stay in registers from one look at
//! the bound to the next. Samples all under 256 are summed from their low bytes, sixteen to
//! a register.

use std::arch::aarch64::{
    uint8x16_t, uint16x8_t, uint32x4_t, vabdq_u8, vaddlvq_u16, vaddq_u32, vaddvq_u32,
    vaddw_high_u16, vaddw_u16, vdupq_n_u8, vdupq_n_u16, vdupq_n_u32, veorq_u16, vget_low_u16,
    vld1q_u16, vmaxq_u16, vminq_u16, vorrq_u16, vpadalq_u8, vreinterpretq_u8_u16, vrhaddq_u8,
    vshrq_n_u16, vsubq_u16, vuzp1q_u8,
};

use crate::simd::held::Held;
use crate::simd::rows::{LOOK, Pair, sad_block_twin};

/// [`crate::simd::rows::sad_block`] on aarch64.
pub(in crate::simd) fn sad_block(pair: &Pair<'_>, stop: u64) -> u64 {
    neon!(sad_block_neon::<false>(pair, stop))
}

/// [`crate::simd::rows::sad_block_narrow`] on aarch64.
pub(in crate::simd) fn sad_block_narrow(pair: &Pair<'_>, stop: u64) -> u64 {
    neon!(sad_block_neon::<true>(pair, stop))
}

/// Eight samples as a register.
#[inline]
#[target_feature(enable = "neon")]
fn load(v: &[u16; 8]) -> uint16x8_t {
    // SAFETY: the array holds the 8 values read.
    unsafe { vld1q_u16(v.as_ptr()) }
}

/// `acc` with the absolute differences of the rows `s` and `a` of `N` samples added, a
/// multiple of 8; if `MEAN`, of `s` and the means of `a` and `with` rounded up. Two
/// registers of 32-bit lanes, a register of samples into each in turn.
#[inline]
#[target_feature(enable = "neon")]
fn add_words<const N: usize, const MEAN: bool>(
    acc: [uint32x4_t; 2],
    s: &[u16; N],
    a: &[u16; N],
    with: &[u16; N],
) -> [uint32x4_t; 2] {
    let [mut even, mut odd] = acc;
    let parts = s.as_chunks::<8>().0.iter().zip(a.as_chunks::<8>().0);
    for (i, ((x, y), w)) in parts.zip(with.as_chunks::<8>().0).enumerate() {
        let (x, y) = (load(x), load(y));
        let y = if MEAN {
            // The mean rounded up without a 17th bit: (y | w) - ((y ^ w) >> 1).
            let w = load(w);
            vsubq_u16(vorrq_u16(y, w), vshrq_n_u16::<1>(veorq_u16(y, w)))
        } else {
            y
        };
        let d = vsubq_u16(vmaxq_u16(x, y), vminq_u16(x, y));
        let into = if i % 2 == 0 { &mut even } else { &mut odd };
        *into = vaddw_high_u16(vaddw_u16(*into, vget_low_u16(d)), d);
    }
    [even, odd]
}

/// The low bytes of sixteen samples: every other byte of two registers.
#[inline]
#[target_feature(enable = "neon")]
fn bytes(v: &[u16; 16]) -> uint8x16_t {
    let ([lo, hi], _) = v.as_chunks::<8>() else {
        return vdupq_n_u8(0);
    };
    vuzp1q_u8(
        vreinterpretq_u8_u16(load(lo)),
        vreinterpretq_u8_u16(load(hi)),
    )
}

/// `acc` with the absolute differences of the rows `s` and `a` of `N` samples under 256
/// added, a multiple of 16, from their low bytes; if `MEAN`, of `s` and the means of `a`
/// and `with` rounded up. A register of 16-bit lanes for each sixteen samples of a row.
#[inline]
#[target_feature(enable = "neon")]
fn add_bytes<const N: usize, const MEAN: bool>(
    acc: [uint16x8_t; 4],
    s: &[u16; N],
    a: &[u16; N],
    with: &[u16; N],
) -> [uint16x8_t; 4] {
    let mut acc = acc;
    let parts = s.as_chunks::<16>().0.iter().zip(a.as_chunks::<16>().0);
    for (((x, y), w), acc) in parts.zip(with.as_chunks::<16>().0).zip(&mut acc) {
        let y = if MEAN {
            vrhaddq_u8(bytes(y), bytes(w))
        } else {
            bytes(y)
        };
        *acc = vpadalq_u8(*acc, vabdq_u8(bytes(x), y));
    }
    acc
}

/// [`crate::simd::rows::sad_block`] for blocks of `N` samples a side, 64 at most, whose rows
/// lie `N` samples or more apart in both planes; from bytes if `NARROW`, every sample then
/// being under 256. Four rows of 64 differences of 16 bits stay well under 2^32, and of
/// bytes under 2^16 in each lane, so the lanes' sum is the rows' sums added.
#[inline]
#[target_feature(enable = "neon")]
fn sized<const N: usize, const MEAN: bool, const NARROW: bool>(
    pair: &Pair<'_>,
    after: usize,
    stop: u64,
) -> u64 {
    let ((block, apart), (against, stride)) = (pair.block, pair.against);
    // Every row is there, checked here once; a plane that ends early goes to the twin.
    let held = (
        Held::<N, u16>::new(block, apart, N),
        Held::<N, u16>::new(against, stride, N),
        against
            .get(after..)
            .and_then(|with| Held::<N, u16>::new(with, stride, N)),
    );
    let (Some(block), Some(against), Some(with)) = held else {
        return sad_block_twin(pair, stop);
    };
    let mut total = 0u64;
    for first in (0..N).step_by(LOOK) {
        if NARROW && N >= 16 {
            let mut acc = [vdupq_n_u16(0); 4];
            for i in first..first + LOOK {
                acc = add_bytes::<N, MEAN>(acc, block.row(i), against.row(i), with.row(i));
            }
            let [a, b, c, d] = acc;
            total += u64::from(vaddlvq_u16(a)) + u64::from(vaddlvq_u16(b));
            total += u64::from(vaddlvq_u16(c)) + u64::from(vaddlvq_u16(d));
        } else {
            let mut acc = [vdupq_n_u32(0); 2];
            for i in first..first + LOOK {
                acc = add_words::<N, MEAN>(acc, block.row(i), against.row(i), with.row(i));
            }
            let [even, odd] = acc;
            total += u64::from(vaddvq_u32(vaddq_u32(even, odd)));
        }
        if total >= stop {
            break;
        }
    }
    total
}

/// [`sized`] against the other plane's samples, or their means if `pair` says so.
#[inline]
#[target_feature(enable = "neon")]
fn either<const N: usize, const NARROW: bool>(pair: &Pair<'_>, stop: u64) -> u64 {
    match pair.mean_with {
        Some(after) => sized::<N, true, NARROW>(pair, after, stop),
        None => sized::<N, false, NARROW>(pair, 0, stop),
    }
}

/// [`crate::simd::rows::sad_block`] with NEON, or [`crate::simd::rows::sad_block_narrow`] if
/// `NARROW`, for the block sizes a search measures, in planes whose rows don't overlap; any
/// other block is summed as the twin sums it.
#[target_feature(enable = "neon")]
fn sad_block_neon<const NARROW: bool>(pair: &Pair<'_>, stop: u64) -> u64 {
    if pair.block.1 < pair.n || pair.against.1 < pair.n {
        return sad_block_twin(pair, stop);
    }
    match pair.n {
        8 => either::<8, NARROW>(pair, stop),
        16 => either::<16, NARROW>(pair, stop),
        32 => either::<32, NARROW>(pair, stop),
        64 => either::<64, NARROW>(pair, stop),
        _ => sad_block_twin(pair, stop),
    }
}
