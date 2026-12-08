//! x86-64: AVX2, which many x86-64 processors lack, checked for at run time.

use crate::filter::{BANDS, Modulation, Synthesis};

/// Whether the processor has AVX2.
pub(super) fn has_avx2() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
}

/// [`Synthesis::run_scalar`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn synthesis(
    bank: &mut Synthesis,
    m: &Modulation,
    perfect: bool,
    slots: &[[f32; BANDS]],
    scale: f32,
    out: &mut [f32],
) {
    // SAFETY: the caller made sure the processor has AVX2, all `synthesis_avx2` is compiled
    // for.
    unsafe { synthesis_avx2(bank, m, perfect, slots, scale, out) }
}

#[target_feature(enable = "avx2")]
fn synthesis_avx2(
    bank: &mut Synthesis,
    m: &Modulation,
    perfect: bool,
    slots: &[[f32; BANDS]],
    scale: f32,
    out: &mut [f32],
) {
    bank.run_scalar(m, perfect, slots, scale, out);
}
