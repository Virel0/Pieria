//! x86-64: SSE4.1, checked for at run time.

/// Calls a function compiled for SSE4.1.
macro_rules! checked {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of SSE4.1, which only
        // `super::level` and `super::sets` make, after `is_x86_feature_detected!("sse4.1")`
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

use std::arch::x86_64::{__m128i, _mm_loadl_epi64, _mm_loadu_si128, _mm_setzero_si128};

/// The `N` samples of `line` from column `x` on, if it holds them all: one comparison with the
/// line's length where the end is worked out once for many lines, which a loop over lines at
/// one column does.
#[inline(always)]
fn held<const N: usize>(line: &[u8], x: usize) -> Option<&[u8; N]> {
    line.get(x..x.checked_add(N)?)?.first_chunk()
}

/// The 8 samples of `line` from column `x` on in the low half, zeros where it doesn't hold
/// them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_8(line: &[u8], x: usize) -> __m128i {
    match held::<8>(line, x) {
        // SAFETY: the array holds the 8 bytes read.
        Some(s) => unsafe { _mm_loadl_epi64(s.as_ptr().cast::<__m128i>()) },
        None => _mm_setzero_si128(),
    }
}

/// The 16 samples of `line` from column `x` on, zeros where it doesn't hold them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_16(line: &[u8], x: usize) -> __m128i {
    match held::<16>(line, x) {
        // SAFETY: the array holds the 16 bytes read.
        Some(s) => unsafe { _mm_loadu_si128(s.as_ptr().cast::<__m128i>()) },
        None => _mm_setzero_si128(),
    }
}
