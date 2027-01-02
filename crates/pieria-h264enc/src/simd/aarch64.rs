//! aarch64: NEON, which every aarch64 processor has; checked for at run time all the same.

/// Calls a function compiled for NEON.
macro_rules! neon {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of NEON, which only
        // `super::level` and `super::sets` make, after `is_aarch64_feature_detected!("neon")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

mod deblock;
mod halves;
mod measures;
mod transform;

pub(super) use deblock::{chroma_across, chroma_down, luma_across, luma_down};
pub(super) use halves::half;
pub(super) use measures::{sad, sad_plane, sad_within, satd, satd_4x4, satd_8x8, squares, sums};
pub(super) use transform::{add_8x8, forward_4x4, forward_8x8, levels};

use std::arch::aarch64::{uint8x8_t, uint8x16_t, vdup_n_u8, vdupq_n_u8, vld1_u8, vld1q_u8};

/// The 8 samples of `line` from column `x` on, zeros where it doesn't hold them.
#[inline]
#[target_feature(enable = "neon")]
fn load_8(line: &[u8], x: usize) -> uint8x8_t {
    match line.get(x..).and_then(<[u8]>::first_chunk::<8>) {
        // SAFETY: the array holds the 8 bytes read.
        Some(s) => unsafe { vld1_u8(s.as_ptr()) },
        None => vdup_n_u8(0),
    }
}

/// The 16 samples of `line` from column `x` on, zeros where it doesn't hold them.
#[inline]
#[target_feature(enable = "neon")]
fn load_16(line: &[u8], x: usize) -> uint8x16_t {
    match line.get(x..).and_then(<[u8]>::first_chunk::<16>) {
        // SAFETY: the array holds the 16 bytes read.
        Some(s) => unsafe { vld1q_u8(s.as_ptr()) },
        None => vdupq_n_u8(0),
    }
}
