//! The CDEF filter with SSE4.1 (`PABSW` and `PSIGNW` are SSSE3's): a row of the block in a
//! register and each tap's neighbours in another, the rows found through one check a tap
//! ([`Held`]) and each tap's strength, shift and weight made into registers once a block.

use std::arch::x86_64::{
    __m128i, _mm_abs_epi16, _mm_add_epi16, _mm_blendv_epi8, _mm_cmpeq_epi16, _mm_cvtsi32_si128,
    _mm_loadl_epi64, _mm_loadu_si128, _mm_max_epi16, _mm_min_epi16, _mm_mullo_epi16,
    _mm_set1_epi16, _mm_setzero_si128, _mm_sign_epi16, _mm_srai_epi16, _mm_srl_epi16,
    _mm_storeu_si128, _mm_sub_epi16,
};

use crate::simd::cdef::{Block, Tap, filter_block_edged_twin, filter_block_twin};
use crate::simd::held::Held;

/// A tap's rows, and its strength in every lane, its shift, and its weight in every lane.
type Made<'a, const N: usize> = (Held<'a, N, u16>, __m128i, __m128i, __m128i);

/// A row of 8 samples as a register, or of 4 with zeros after them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn lanes<const N: usize>(row: &[u16; N]) -> __m128i {
    if let Some(eight) = row.first_chunk::<8>() {
        // SAFETY: the array holds the 8 values of 16 bits read, at any alignment.
        unsafe { _mm_loadu_si128(eight.as_ptr().cast::<__m128i>()) }
    } else if let Some(four) = row.first_chunk::<4>() {
        // SAFETY: the array holds the 4 values of 16 bits, 64 bits, read.
        unsafe { _mm_loadl_epi64(four.as_ptr().cast::<__m128i>()) }
    } else {
        _mm_setzero_si128()
    }
}

/// [`crate::simd::cdef::filter_block`] with SSE4.1, or
/// [`crate::simd::cdef::filter_block_edged`] if `EDGED`, for blocks of 8 × 8 and 4 × 4.
#[target_feature(enable = "sse4.1")]
pub(super) fn block<const EDGED: bool>(block: &Block<'_>, taps: &[Tap], out: &mut [[u16; 8]; 8]) {
    let done = match block.n {
        8 => sized::<8, EDGED>(block, taps, out),
        4 => sized::<4, EDGED>(block, taps, out),
        _ => None,
    };
    if done.is_none() {
        match EDGED {
            true => filter_block_edged_twin(block, taps, out),
            false => filter_block_twin(block, taps, out),
        }
    }
}

/// [`block`] for a block `N` wide and up to 12 taps; none, with nothing written, if the
/// window doesn't hold a row of them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sized<const N: usize, const EDGED: bool>(
    block: &Block<'_>,
    taps: &[Tap],
    out: &mut [[u16; 8]; 8],
) -> Option<()> {
    let rows = |after: usize| Held::<N, u16>::new(block.window.get(after..)?, block.stride, N);
    let own = rows(block.own)?;
    let zero = _mm_setzero_si128();
    let mut made: [Made<'_, N>; 12] = [(own, zero, zero, zero); 12];
    if taps.len() > made.len() {
        return None;
    }
    for (slot, &(after, weight, strength, adjust)) in made.iter_mut().zip(taps) {
        let shift = _mm_cvtsi32_si128(adjust as i32);
        *slot = (
            rows(after)?,
            _mm_set1_epi16(strength),
            shift,
            _mm_set1_epi16(weight),
        );
    }
    let gone = _mm_set1_epi16(-1);
    for (i, line) in out.iter_mut().enumerate().take(N) {
        let v = lanes(own.row(i));
        let (mut sum, mut min, mut max) = (zero, v, v);
        for (held, strength, shift, weight) in made.iter().take(taps.len()) {
            let s = lanes(held.row(i));
            // A neighbour outside the frame, all ones, counts as the sample itself.
            let s = match EDGED {
                true => _mm_blendv_epi8(s, v, _mm_cmpeq_epi16(s, gone)),
                false => s,
            };
            let diff = _mm_sub_epi16(s, v);
            let size = _mm_abs_epi16(diff);
            let left = _mm_sub_epi16(*strength, _mm_srl_epi16(size, *shift));
            let magnitude = _mm_min_epi16(_mm_max_epi16(left, zero), size);
            let signed = _mm_sign_epi16(magnitude, diff);
            sum = _mm_add_epi16(sum, _mm_mullo_epi16(*weight, signed));
            min = _mm_min_epi16(min, s);
            max = _mm_max_epi16(max, s);
        }
        // 8 + sum - (sum < 0): the shift gives -1 in a lane below zero.
        let rounded = _mm_add_epi16(
            _mm_add_epi16(sum, _mm_set1_epi16(8)),
            _mm_srai_epi16::<15>(sum),
        );
        let filtered = _mm_add_epi16(v, _mm_srai_epi16::<4>(rounded));
        let held = _mm_min_epi16(_mm_max_epi16(filtered, min), max);
        let mut lanes = [0u16; 8];
        // SAFETY: the array holds the 8 values written.
        unsafe { _mm_storeu_si128(lanes.as_mut_ptr().cast::<__m128i>(), held) };
        for (d, &lane) in line.iter_mut().zip(&lanes).take(N) {
            *d = lane;
        }
    }
    Some(())
}
