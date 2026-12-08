//! aarch64: NEON, whose fused multiply-add every aarch64 processor has, checked for at run time
//! all the same (`docs/decisions/simd.md`). The compiler doesn't fuse a multiplication with an
//! addition unless asked, so the gain is the code's asking.

use crate::celt::{CeltDecoder, Header};

/// Whether the processor has NEON, which the functions here are compiled for.
pub(super) fn has_neon() -> bool {
    std::arch::is_aarch64_feature_detected!("neon")
}

/// [`CeltDecoder::synthesize_with`] fused, with NEON.
///
/// # Safety
///
/// The processor must have NEON, as [`has_neon`] checks.
#[inline]
pub(super) unsafe fn synthesize(
    d: &mut CeltDecoder,
    n: usize,
    lm: usize,
    header: &Header,
    out: &mut [f32],
    stride: usize,
) {
    // SAFETY: the caller made sure the processor has NEON, all `synthesize_neon` is compiled
    // for.
    unsafe { synthesize_neon(d, n, lm, header, out, stride) }
}

#[target_feature(enable = "neon")]
fn synthesize_neon(
    d: &mut CeltDecoder,
    n: usize,
    lm: usize,
    header: &Header,
    out: &mut [f32],
    stride: usize,
) {
    d.synthesize_with::<true>(n, lm, header, out, stride);
}

/// [`crate::celt::pvq::rotate_with`] fused, with NEON.
///
/// # Safety
///
/// The processor must have NEON, as [`has_neon`] checks.
#[inline]
pub(super) unsafe fn spread(x: &mut [f32], dir: i32, blocks: usize, k: usize, spread: u32) {
    // SAFETY: the caller made sure the processor has NEON, all `spread_neon` is compiled for.
    unsafe { spread_neon(x, dir, blocks, k, spread) }
}

#[target_feature(enable = "neon")]
fn spread_neon(x: &mut [f32], dir: i32, blocks: usize, k: usize, spread: u32) {
    crate::celt::pvq::rotate_with::<true>(x, dir, blocks, k, spread);
}
