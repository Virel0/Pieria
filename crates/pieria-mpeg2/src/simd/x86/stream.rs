//! Samples written past the processor's caches (`crate::simd::stream`), and samples asked for
//! before they are read (`crate::simd::fetch`). Other threads see the first kind of store in order
//! only after a fence, which the function that makes them ends with.

use std::arch::x86_64::{
    __m128i, _MM_HINT_T0, _mm_loadu_si128, _mm_prefetch, _mm_sfence, _mm_storeu_si128,
    _mm_stream_si128,
};

use crate::simd::rows_of;

/// Bytes in a line of the processor's caches.
const CACHE_LINE: usize = 64;

/// Sixteen samples.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load(from: &[u8; 16]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// Stores `v` at `to`, past the caches if `past` and `to` lies on a register's place. The caller
/// fences before it returns.
#[inline]
#[target_feature(enable = "sse4.1")]
fn put(to: &mut [u8; 16], v: __m128i, past: bool) {
    let place = to.as_mut_ptr().cast::<__m128i>();
    // Miri doesn't know the instruction.
    if past && place.is_aligned() && !cfg!(miri) {
        // SAFETY: the store writes the 16 bytes of the array, which starts at a multiple of 16 as
        // just checked.
        unsafe { _mm_stream_si128(place, v) };
    } else {
        // SAFETY: the store writes the 16 bytes of the array, and needs no alignment.
        unsafe { _mm_storeu_si128(place, v) };
    }
}

/// [`crate::simd::stream`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(super) fn stream<const W: usize>(from: &[[u8; W]], to: &mut [u8], stride: usize) {
    for (from, to) in rows_of(from, to, stride) {
        let past = to.as_ptr().addr().is_multiple_of(CACHE_LINE);
        let (from, to) = (from.as_chunks().0, to.as_chunks_mut().0);
        for (from, to) in from.iter().zip(to) {
            put(to, load(from), past);
        }
    }
    // Nor does Miri know this one, and there the stores were ordinary ones.
    if !cfg!(miri) {
        _mm_sfence();
    }
}

/// [`crate::simd::fetch`].
#[inline]
pub(in crate::simd) fn fetch(lines: &[u8], stride: usize, across: usize) {
    for line in lines.chunks(stride.max(1)) {
        for sample in line.iter().take(across).step_by(CACHE_LINE) {
            // Miri doesn't know the instruction.
            if !cfg!(miri) {
                // SAFETY: a hint, which reads nothing the program sees, at a sample's place.
                unsafe { _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(sample).cast()) };
            }
        }
    }
}
