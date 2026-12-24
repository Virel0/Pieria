//! Vector instructions for the loops where a benchmark showed a gain (`docs/decisions/simd.md`):
//! SSE4.1 on x86-64 for sums of products. The plain x86-64 the crate is compiled for has no
//! 32-bit multiplication in vectors, and the compiler doesn't find the instructions that
//! multiply pairs of numbers and add the two products. Elsewhere, and in every other loop,
//! what the compiler makes of the plain Rust was as fast or faster.
//!
//! Each function here has a twin in plain Rust, which is what every other processor runs, and
//! what the tests and the `hevc_simd` fuzz target compare it with, bit for bit.
//!
//! The only `unsafe` is calling a function compiled for the instructions right after checking
//! at run time that the processor has them, and loads and stores of whole arrays the types give
//! the length of. Numbers come from slices through `first` and go back through `put`, both
//! checked.
//!
//! - **Interpolation** (8.5.3.3.3) from samples of 10 bits, and down the lines a filter across
//!   left: the sums in 32-bit lanes, whose low halves are kept, not saturated, since that is
//!   what the twin keeps. From samples of 8 bits: in 16-bit lanes, which hold every sum, as
//!   the positive taps come to 88 at most and the negative ones to -24, and no pair of
//!   products passes 16 bits either.
//! - **A stage of the inverse DCT** of 8 samples and more (8.6.4.2): the twin's sums, eight
//!   columns at a time. Blocks of 4 were no faster so. At most 32 products of 16 bits and 90
//!   are added, which 32 bits hold, so their order doesn't matter; the narrowing saturates,
//!   which is the clip a stage ends with.

use crate::inter::interp::{self, Source};
use crate::transform::Kind;
use crate::transform::stage as twin;

#[cfg(target_arch = "x86_64")]
mod x86;

/// Filters the `wh` samples of 10 bits from `src` across with `taps`, an interpolation
/// filter's, into `out`, a line after another, the sums shifted down by `shift`.
pub(crate) fn across_words<const N: usize>(
    src: Source<'_, u16>,
    wh: [usize; 2],
    taps: &[i16; N],
    shift: u32,
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { x86::across_words(src, wh, taps, shift, out) };
    }
    interp::across(src, wh, taps, shift, out);
}

/// [`across_words`], down.
pub(crate) fn down_words<const N: usize>(
    src: Source<'_, u16>,
    wh: [usize; 2],
    taps: &[i16; N],
    shift: u32,
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::down_words(src, wh, taps, shift, out) };
    }
    interp::down(src, wh, taps, shift, out);
}

/// Filters the `wh` samples of 8 bits from `src` across with `taps`, an interpolation filter's,
/// into `out`, a line after another.
pub(crate) fn across_bytes<const N: usize>(
    src: Source<'_, u8>,
    wh: [usize; 2],
    taps: &[i16; N],
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::across_bytes(src, wh, taps, out) };
    }
    interp::across(src, wh, taps, 0, out);
}

/// [`across_bytes`], down.
pub(crate) fn down_bytes<const N: usize>(
    src: Source<'_, u8>,
    wh: [usize; 2],
    taps: &[i16; N],
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::down_bytes(src, wh, taps, out) };
    }
    interp::down(src, wh, taps, 0, out);
}

/// Filters the lines a filter across left down, the sums shifted down by 6.
pub(crate) fn down_again<const N: usize>(
    src: Source<'_, i16>,
    wh: [usize; 2],
    taps: &[i16; N],
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::down_words(src, wh, taps, 6, out) };
    }
    interp::down_again(src, wh, taps, out);
}

/// Transforms the first `columns` columns of the `n` by `n` block `input` as [`twin::run`]
/// does, whose numbers it gives in the first `columns` lines of `out`.
pub(crate) fn stage(
    kind: Kind,
    input: &[i16],
    n: usize,
    area: [usize; 2],
    shift: u32,
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if kind == Kind::Dct && n >= 8 && x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe {
            match n {
                8 => x86::stage::<8>(input, area, shift, out),
                16 => x86::stage::<16>(input, area, shift, out),
                _ => x86::stage::<32>(input, area, shift, out),
            }
        };
    }
    twin::run(kind, input, n, area, shift, out);
}

#[cfg(test)]
mod tests;
