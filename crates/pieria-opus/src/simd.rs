//! CELT's synthesis and its spreading rotation compiled a second time for fused multiply-add
//! (FMA), with AVX2 on x86-64 and NEON on aarch64, where a benchmark showed a gain (`docs/decisions/simd.md`), beside their
//! twins, the same Rust code with each product rounded before it is added, which every other
//! processor runs and which tests and the `opus_twins` fuzz target compare with.
//!
//! The code is the same; [`madd`] picks the arithmetic. With FMA a product added to something
//! is rounded once, with the sum, instead of twice, so the two give slightly different numbers:
//! the tests and the fuzz target compare them within a tolerance stated beside each, not bit
//! for bit. The twin gives the same bits as before FMA was added.
//!
//! - **Synthesis** ([`crate::celt::CeltDecoder::synthesize_with`]): the inverse MDCT and its
//!   FFT, the window, the post-filter and the de-emphasis (RFC 6716, 4.3.7).
//! - **The spreading rotation** ([`crate::celt::pvq::rotate_with`], 4.3.4.3), whose passes
//!   carry each value into the next, so a fused step shortens the chain.
//!
//! The only `unsafe` is calling those functions right after checking at run time that the
//! processor has the instructions.

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "x86_64")]
mod x86;

use crate::celt::{CeltDecoder, Header};

/// `a` times `b` plus `c`: with `FMA`, rounded once (`f32::mul_add`); without, the product
/// rounded and then the sum, as `a * b + c` is.
#[inline(always)]
pub(crate) fn madd<const FMA: bool>(a: f32, b: f32, c: f32) -> f32 {
    if FMA { a.mul_add(b, c) } else { a * b + c }
}

/// Whether this processor runs the fused code.
pub(crate) fn fused() -> bool {
    #[cfg(target_arch = "x86_64")]
    return x86::has_avx2_fma();
    #[cfg(target_arch = "aarch64")]
    return aarch64::has_neon();
    #[allow(unreachable_code)]
    false
}

/// [`CeltDecoder::synthesize_with`]: fused, with AVX2 on x86-64, where the processor has FMA
/// (and AVX2 on x86-64), else the twin.
#[inline]
pub(crate) fn synthesize(
    d: &mut CeltDecoder,
    n: usize,
    lm: usize,
    header: &Header,
    out: &mut [f32],
    stride: usize,
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2_fma() {
        // SAFETY: `has_avx2_fma` just said this processor has AVX2 and FMA.
        unsafe { x86::synthesize(d, n, lm, header, out, stride) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        // SAFETY: `has_neon` just said this processor has NEON.
        unsafe { aarch64::synthesize(d, n, lm, header, out, stride) };
        return;
    }
    d.synthesize_with::<false>(n, lm, header, out, stride);
}

/// [`crate::celt::pvq::rotate_with`]: fused, with AVX2 on x86-64, where the processor has FMA
/// (and AVX2 on x86-64), else the twin.
#[inline]
pub(crate) fn spread(x: &mut [f32], dir: i32, blocks: usize, k: usize, spread: u32) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2_fma() {
        // SAFETY: `has_avx2_fma` just said this processor has AVX2 and FMA.
        unsafe { x86::spread(x, dir, blocks, k, spread) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        // SAFETY: `has_neon` just said this processor has NEON.
        unsafe { aarch64::spread(x, dir, blocks, k, spread) };
        return;
    }
    crate::celt::pvq::rotate(x, dir, blocks, k, spread);
}

#[cfg(test)]
mod tests;
