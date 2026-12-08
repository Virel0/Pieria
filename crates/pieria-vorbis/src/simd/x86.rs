//! x86-64: AVX2, which many x86-64 processors lack, checked for at run time.

use pieria_core::Error;

use crate::decoder::{Codec, Worker};
use crate::imdct::{Imdct, Work};

/// Whether the processor has AVX2, the instruction set the functions here are compiled for.
pub(super) fn has_avx2() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
}

/// [`Worker::windowed_inlined`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn windowed(
    w: &mut Worker,
    codec: &Codec,
    packet: &[u8],
    out: &mut Vec<f32>,
) -> Result<usize, Error> {
    // SAFETY: the caller made sure the processor has AVX2, all `windowed_avx2` is compiled for.
    unsafe { windowed_avx2(w, codec, packet, out) }
}

#[target_feature(enable = "avx2")]
fn windowed_avx2(
    w: &mut Worker,
    codec: &Codec,
    packet: &[u8],
    out: &mut Vec<f32>,
) -> Result<usize, Error> {
    w.windowed_inlined(codec, packet, out)
}

/// [`Imdct::inverse_inlined`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn imdct(t: &Imdct, input: &[f32], output: &mut [f32], work: &mut Work) {
    // SAFETY: the caller made sure the processor has AVX2, all `imdct_avx2` is compiled for.
    unsafe { imdct_avx2(t, input, output, work) }
}

#[target_feature(enable = "avx2")]
fn imdct_avx2(t: &Imdct, input: &[f32], output: &mut [f32], work: &mut Work) {
    t.inverse_inlined(input, output, work);
}
