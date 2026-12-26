//! Finished samples written past the processor's caches ([`crate::simd::stream`] says why).
//! Other threads see such stores in order only after a fence, which both functions end with.

use std::arch::x86_64::{__m128i, _mm_loadu_si128, _mm_sfence, _mm_storeu_si128, _mm_stream_si128};

use crate::sample::Deep;

/// Writes the 16 bytes of `from` over `to`, past the caches where `to` lies on a register's
/// place. The caller fences before it returns.
#[inline]
#[target_feature(enable = "sse2")]
fn store<S: Copy, const N: usize>(from: &[S; N], to: &mut [S; N]) {
    const { assert!(size_of::<[S; N]>() == 16) };
    // SAFETY: the load reads the 16 bytes of the array, as asserted, at any alignment. The two
    // callers' samples are bytes and `Deep`, one or two bytes with no padding.
    let v = unsafe { _mm_loadu_si128(from.as_ptr().cast::<__m128i>()) };
    let to = to.as_mut_ptr().cast::<__m128i>();
    // Miri doesn't know the instruction.
    if to.is_aligned() && !cfg!(miri) {
        // SAFETY: the store writes the 16 bytes of the array, which starts at a multiple of 16
        // as just checked, with samples read from another.
        unsafe { _mm_stream_si128(to, v) };
    } else {
        // SAFETY: the store writes the 16 bytes of the array, as above, at any alignment.
        unsafe { _mm_storeu_si128(to, v) };
    }
}

/// Orders the stores [`store`] made before whatever this thread does next.
#[inline]
#[target_feature(enable = "sse2")]
fn fence() {
    // Nor does Miri know this one, and there the stores were ordinary ones.
    if !cfg!(miri) {
        _mm_sfence();
    }
}

/// Copies `from` over `to`, as far as both go, `N` samples a register.
#[inline]
#[target_feature(enable = "sse2")]
fn copy<S: Copy, const N: usize>(from: &[S], to: &mut [S]) {
    let ((from, last), (to, end)) = (from.as_chunks::<N>(), to.as_chunks_mut::<N>());
    for (from, to) in from.iter().zip(to) {
        store(from, to);
    }
    fence();
    for (to, &from) in end.iter_mut().zip(last) {
        *to = from;
    }
}

/// [`crate::simd::stream`] with SSE2; the two are of one length.
#[target_feature(enable = "sse2")]
pub(in crate::simd) fn bytes(from: &[u8], to: &mut [u8]) {
    copy::<u8, 16>(from, to);
}

/// [`bytes`] for samples above 8 bits.
#[target_feature(enable = "sse2")]
pub(in crate::simd) fn deep<const B: u32>(from: &[Deep<B>], to: &mut [Deep<B>]) {
    copy::<Deep<B>, 8>(from, to);
}
