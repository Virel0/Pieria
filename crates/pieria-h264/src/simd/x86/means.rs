//! Means of two predictions' samples, rounded up, with SSE2.

use std::arch::x86_64::{_mm_avg_epu8, _mm_cvtsi64_si128, _mm_cvtsi128_si64};

use super::mc::{load16, store};

/// [`crate::simd::average`] on x86-64.
pub(in crate::simd) fn average(out: &mut [u8; 256], other: &[u8; 256], wh: (usize, usize)) {
    // SAFETY: the kernel needs SSE2, which `has_sse2` said the processor has before the caller
    // came here.
    unsafe {
        match wh.0 {
            16 => average_sse2::<16>(out, other, wh.1),
            8 => average_sse2::<8>(out, other, wh.1),
            _ => average_sse2::<4>(out, other, wh.1),
        }
    }
}

/// [`crate::simd::block`]'s means of the eight bytes of two words on x86-64.
#[inline(always)]
pub(in crate::simd) fn mean_word(x: u64, z: u64) -> u64 {
    // SAFETY: `mean_word_sse2` needs SSE2, which `has_sse2` said the processor has before the
    // caller came here.
    unsafe { mean_word_sse2(x, z) }
}

/// [`mean_word`] with SSE2.
#[inline]
#[target_feature(enable = "sse2")]
fn mean_word_sse2(x: u64, z: u64) -> u64 {
    let [x, z] = [x, z].map(|v| _mm_cvtsi64_si128(v as i64));
    _mm_cvtsi128_si64(_mm_avg_epu8(x, z)) as u64
}

/// [`average`] with SSE2: rounding means of bytes.
#[inline]
#[target_feature(enable = "sse2")]
fn average_sse2<const W: usize>(out: &mut [u8; 256], other: &[u8; 256], h: usize) {
    for (o, p) in out
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .zip(other.as_chunks::<16>().0)
        .take(h)
    {
        let v = _mm_avg_epu8(load16(o), load16(p));
        store::<W>(o, v);
    }
}
