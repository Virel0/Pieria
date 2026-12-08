//! x86-64: AVX2 and FMA, which many x86-64 processors lack, checked for at run time.

use crate::celt::{CeltDecoder, Header};

/// Whether the processor has AVX2 and FMA, every instruction set the functions here are
/// compiled for.
pub(super) fn has_avx2_fma() -> bool {
    std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
}

/// [`CeltDecoder::synthesize_with`] fused, with AVX2 and FMA.
///
/// # Safety
///
/// The processor must have AVX2 and FMA, as [`has_avx2_fma`] checks.
#[inline]
pub(super) unsafe fn synthesize(
    d: &mut CeltDecoder,
    n: usize,
    lm: usize,
    header: &Header,
    out: &mut [f32],
    stride: usize,
) {
    // SAFETY: the caller made sure the processor has AVX2 and FMA, all `synthesize_fma` is
    // compiled for.
    unsafe { synthesize_fma(d, n, lm, header, out, stride) }
}

#[target_feature(enable = "avx2,fma")]
fn synthesize_fma(
    d: &mut CeltDecoder,
    n: usize,
    lm: usize,
    header: &Header,
    out: &mut [f32],
    stride: usize,
) {
    d.synthesize_with::<true>(n, lm, header, out, stride);
}

/// [`crate::celt::pvq::rotate_with`] fused, with AVX2 and FMA.
///
/// # Safety
///
/// The processor must have AVX2 and FMA, as [`has_avx2_fma`] checks.
#[inline]
pub(super) unsafe fn spread(x: &mut [f32], dir: i32, blocks: usize, k: usize, spread: u32) {
    // SAFETY: the caller made sure the processor has AVX2 and FMA, all `spread_fma` is
    // compiled for.
    unsafe { spread_fma(x, dir, blocks, k, spread) }
}

#[target_feature(enable = "avx2,fma")]
fn spread_fma(x: &mut [f32], dir: i32, blocks: usize, k: usize, spread: u32) {
    crate::celt::pvq::rotate_with::<true>(x, dir, blocks, k, spread);
}
