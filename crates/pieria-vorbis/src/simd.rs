//! A packet's decode up to its windowed block, and the inverse MDCT on its own, compiled a
//! second time for AVX2, where a benchmark showed a gain (`docs/decisions/simd.md`), beside
//! their twin, the same Rust code compiled for every x86-64 processor, which every other
//! processor runs and which tests and the `vorbis_twins` fuzz target compare them with, bit for
//! bit.
//!
//! The code is the same; only the instructions the compiler may pick differ: AVX2's wider
//! registers and three-operand instructions for the FFT's arrays of four, the floor's runs, the
//! residues' vectors, the inverse coupling and the window. The compiler neither reorders
//! floating-point arithmetic nor fuses a multiplication with an addition unless asked, and isn't
//! asked here (no FMA, which was measured and gained nothing here over AVX2 alone), so both
//! give the same bits.
//!
//! - **A packet's windowed block** ([`Worker::windowed_inlined`]): Vorbis's decode.
//! - **The inverse MDCT** ([`Imdct::inverse_inlined`]), for AAC's decoder (`pieria-aac`), which
//!   shares it.
//!
//! The only `unsafe` is calling those functions right after checking at run time that the
//! processor has the instructions.

#[cfg(target_arch = "x86_64")]
mod x86;

use pieria_core::Error;

use crate::decoder::{Codec, Worker};
use crate::imdct::{Imdct, Work};

/// Whether this processor runs the code for wider instructions.
pub(crate) fn wide() -> bool {
    #[cfg(target_arch = "x86_64")]
    return x86::has_avx2();
    #[allow(unreachable_code)]
    false
}

/// [`Worker::windowed`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn windowed(
    w: &mut Worker,
    codec: &Codec,
    packet: &[u8],
    out: &mut Vec<f32>,
) -> Result<usize, Error> {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        return unsafe { x86::windowed(w, codec, packet, out) };
    }
    w.windowed_inlined(codec, packet, out)
}

/// [`Imdct::inverse`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn imdct(t: &Imdct, input: &[f32], output: &mut [f32], work: &mut Work) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        unsafe { x86::imdct(t, input, output, work) };
        return;
    }
    t.inverse_inlined(input, output, work);
}

#[cfg(test)]
mod tests;
