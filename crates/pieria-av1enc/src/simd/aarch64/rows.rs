//! A block's sum of absolute differences with NEON, for the block sizes a search measures:
//! each row is a fixed number of registers of eight 16-bit samples, read from its plane's
//! row without a check for each, and the sums stay in a register from one look at the
//! bound to the next. The compiler's own NEON code for the twins sums a row as fast; what
//! this saves is the finding and bounding of every row.

use std::arch::aarch64::{
    uint16x8_t, uint32x4_t, vaddvq_u32, vaddw_high_u16, vaddw_u16, vdupq_n_u32, veorq_u16,
    vget_low_u16, vld1q_u16, vmaxq_u16, vminq_u16, vorrq_u16, vshrq_n_u16, vsubq_u16,
};

use crate::simd::rows::{LOOK, Pair, sad_block_twin};

/// [`crate::simd::rows::sad_block`] on aarch64.
pub(in crate::simd) fn sad_block(pair: &Pair<'_>, stop: u64) -> u64 {
    neon!(sad_block_neon(pair, stop))
}

/// Eight samples as a register.
#[inline]
#[target_feature(enable = "neon")]
fn load_u16(v: &[u16; 8]) -> uint16x8_t {
    // SAFETY: the array holds the 8 values read.
    unsafe { vld1q_u16(v.as_ptr()) }
}

/// Adds to the four 32-bit lanes of `acc` the absolute differences of the rows `s` and `a`
/// of `N` samples, a multiple of 8, or of `s` and the means of `a` and `with` rounded up.
#[inline]
#[target_feature(enable = "neon")]
fn add_row<const N: usize>(
    acc: uint32x4_t,
    s: &[u16; N],
    a: &[u16; N],
    with: Option<&[u16; N]>,
) -> uint32x4_t {
    let (ps, pa) = (s.as_chunks::<8>().0, a.as_chunks::<8>().0);
    let pw = with.map(|w| w.as_chunks::<8>().0);
    let mut acc = acc;
    for (i, (x, y)) in ps.iter().zip(pa).enumerate() {
        let (x, y) = (load_u16(x), load_u16(y));
        let y = match pw.and_then(|w| w.get(i)) {
            Some(w) => {
                // The mean rounded up without a 17th bit: (y | w) - ((y ^ w) >> 1).
                let w = load_u16(w);
                vsubq_u16(vorrq_u16(y, w), vshrq_n_u16::<1>(veorq_u16(y, w)))
            }
            None => y,
        };
        let d = vsubq_u16(vmaxq_u16(x, y), vminq_u16(x, y));
        acc = vaddw_high_u16(vaddw_u16(acc, vget_low_u16(d)), d);
    }
    acc
}

/// [`crate::simd::rows::sad_block`] for blocks of `N` samples a side, 64 at most, whose rows
/// lie `N` samples or more apart in both planes. Four rows of 64 differences of 16 bits
/// stay well under 2^32, so the lanes' sum is the rows' sums added.
#[inline]
#[target_feature(enable = "neon")]
fn sized<const N: usize>(pair: &Pair<'_>, stop: u64) -> u64 {
    let ((block, apart), (against, stride)) = (pair.block, pair.against);
    // The rows the means are taken with, a row every `stride` like those of `against`.
    let mut with = match pair.mean_with {
        Some(after) => match against.get(after..) {
            Some(with) => Some(with.chunks(stride)),
            None => return 0,
        },
        None => None,
    };
    let mut against = against.chunks(stride);
    let mut total = 0u64;
    let mut acc = vdupq_n_u32(0);
    for (i, s) in block.chunks(apart).take(N).enumerate() {
        let w = match with.as_mut() {
            Some(rows) => match rows.next().and_then(|r| r.first_chunk::<N>()) {
                Some(w) => Some(w),
                None => break,
            },
            None => None,
        };
        let (Some(s), Some(a)) = (
            s.first_chunk::<N>(),
            against.next().and_then(|r| r.first_chunk::<N>()),
        ) else {
            break;
        };
        acc = add_row(acc, s, a, w);
        if i % LOOK == LOOK - 1 {
            total += u64::from(vaddvq_u32(acc));
            acc = vdupq_n_u32(0);
            if total >= stop {
                break;
            }
        }
    }
    total + u64::from(vaddvq_u32(acc))
}

/// [`crate::simd::rows::sad_block`] with NEON, for the block sizes a search measures, in
/// planes whose rows don't overlap; any other block is summed as the twin sums it.
#[target_feature(enable = "neon")]
fn sad_block_neon(pair: &Pair<'_>, stop: u64) -> u64 {
    if pair.block.1 < pair.n || pair.against.1 < pair.n {
        return sad_block_twin(pair, stop);
    }
    match pair.n {
        8 => sized::<8>(pair, stop),
        16 => sized::<16>(pair, stop),
        32 => sized::<32>(pair, stop),
        64 => sized::<64>(pair, stop),
        _ => sad_block_twin(pair, stop),
    }
}
