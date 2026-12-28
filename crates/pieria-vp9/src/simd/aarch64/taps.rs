//! The interpolation filters' sums for samples of 8 bits with NEON: sixteen places at once,
//! each tap's products added to sums of 16 bits by a widening multiply-accumulate
//! (`inter/taps.rs` has the arithmetic and its twin).

use std::arch::aarch64::{
    uint8x8_t, uint8x16_t, uint16x8_t, vcombine_u8, vdup_n_u8, vdupq_n_u16, vget_high_u8,
    vget_low_u8, vld1_u8, vld1q_u8, vmlal_u8, vmlsl_u8, vqmovn_u16, vqsubq_u16, vshrq_n_u16,
    vst1_u8, vst1q_u8,
};

use crate::inter::taps::{Block, START, plain_row};

#[inline]
#[target_feature(enable = "neon")]
fn load16(from: &[u8; 16]) -> uint8x16_t {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { vld1q_u8(from.as_ptr()) }
}

#[inline]
#[target_feature(enable = "neon")]
fn load8(from: &[u8; 8]) -> uint8x8_t {
    // SAFETY: the array holds the 8 bytes read.
    unsafe { vld1_u8(from.as_ptr()) }
}

/// `sums` and each of `samples` times `tap`.
#[inline]
#[target_feature(enable = "neon")]
fn accumulate(sums: uint16x8_t, samples: uint8x8_t, tap: i16) -> uint16x8_t {
    let by = vdup_n_u8(tap.unsigned_abs() as u8);
    if tap < 0 {
        vmlsl_u8(sums, samples, by)
    } else {
        vmlal_u8(sums, samples, by)
    }
}

/// The samples the sums stand for: `Round2`, less what the sums started above, held to a
/// byte.
#[inline]
#[target_feature(enable = "neon")]
fn finish(sums: uint16x8_t) -> uint8x8_t {
    vqmovn_u16(vqsubq_u16(vshrq_n_u16::<7>(sums), vdupq_n_u16(128)))
}

/// [`crate::simd::eight_tap`] with NEON.
#[target_feature(enable = "neon")]
pub(crate) fn run(block: Block<'_, u8>) {
    let [w, h] = block.size;
    for (y, out) in block
        .out
        .chunks_mut(block.out_stride.max(1))
        .take(h)
        .enumerate()
    {
        let row = block.src.get(y * block.src_stride..).unwrap_or_default();
        let Some(out) = out.get_mut(..w) else {
            return;
        };
        let mut x = 0;
        while let Some(to) = out.get_mut(x..).and_then(|o| o.first_chunk_mut::<16>()) {
            let (mut low, mut high) = (vdupq_n_u16(START), vdupq_n_u16(START));
            let mut whole = true;
            for (k, &tap) in block.taps.iter().enumerate() {
                let from = row
                    .get(x + k * block.step..)
                    .and_then(|r| r.first_chunk::<16>());
                let Some(from) = from else {
                    whole = false;
                    break;
                };
                if tap != 0 {
                    let samples = load16(from);
                    low = accumulate(low, vget_low_u8(samples), tap);
                    high = accumulate(high, vget_high_u8(samples), tap);
                }
            }
            if !whole {
                break;
            }
            // SAFETY: the array holds the 16 bytes written.
            unsafe { vst1q_u8(to.as_mut_ptr(), vcombine_u8(finish(low), finish(high))) };
            x += 16;
        }
        while x < w {
            let mut sums = vdupq_n_u16(START);
            let mut whole = true;
            for (k, &tap) in block.taps.iter().enumerate() {
                let from = row
                    .get(x + k * block.step..)
                    .and_then(|r| r.first_chunk::<8>());
                let Some(from) = from else {
                    whole = false;
                    break;
                };
                if tap != 0 {
                    sums = accumulate(sums, load8(from), tap);
                }
            }
            let Some(to) = out.get_mut(x..) else {
                return;
            };
            if !whole {
                // The row ends within the eight samples: one place at a time.
                plain_row(row.get(x..).unwrap_or_default(), block.step, block.taps, to);
                break;
            }
            let mut made = [0u8; 8];
            // SAFETY: the array holds the 8 bytes written.
            unsafe { vst1_u8(made.as_mut_ptr(), finish(sums)) };
            to.iter_mut().zip(made).for_each(|(to, s)| *to = s);
            x += 8;
        }
    }
}
