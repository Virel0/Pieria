//! Inter prediction's interpolation, each filter by the vector units where the processor has
//! them and by its twin in [`interp`] where not.

#[cfg(target_arch = "aarch64")]
use super::aarch64;
#[cfg(target_arch = "x86_64")]
use super::x86;
use crate::mc::interp::{self, Src};

/// The luma half samples `b` (8-241, 8-243) of a block `w` (16, 8 or 4) by `h` (at most 16)
/// from rows `r0..r0 + h` of `src` (`r0` 2 or 3), into `out` with rows 16 apart. `src` holds
/// the block's samples with 2 columns and rows before and 3 after.
pub(crate) fn luma_horizontal(src: Src<'_>, r0: usize, wh: (usize, usize), out: &mut [u8; 256]) {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::luma_horizontal(src, r0, wh, out);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_ssse3() {
        return x86::luma_horizontal(src, r0, wh, out);
    }
    interp::horizontal_twin(src, r0, wh, out);
}

/// The luma half samples `h` (8-242, 8-244) of a block `w` by `h` from columns from `c0` (2 or
/// 3) of `src`, into `out`.
pub(crate) fn luma_vertical(src: Src<'_>, c0: usize, wh: (usize, usize), out: &mut [u8; 256]) {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::luma_vertical(src, c0, wh, out);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_ssse3() {
        return x86::luma_vertical(src, c0, wh, out);
    }
    interp::vertical_twin(src, c0, wh, out);
}

/// The luma centre half samples `j` (8-245) of a block `w` by `h`, into `out`.
pub(crate) fn luma_centre(src: Src<'_>, wh: (usize, usize), out: &mut [u8; 256]) {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::luma_centre(src, wh, out);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_ssse3() {
        return x86::luma_centre(src, wh, out);
    }
    interp::centre_twin(src, wh, out);
}

/// Replaces each of the `w` by `h` samples of `out` by its mean with `other`'s, rounded up.
pub(crate) fn average(out: &mut [u8; 256], other: &[u8; 256], wh: (usize, usize)) {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::average(out, other, wh);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::average(out, other, wh);
    }
    interp::average_twin(out, other, wh);
}

/// The luma samples at quarters (`fx`, `fy`) of a sample, one of them odd, of a block `w` by `h`
/// (table 8-12), into `out`: the means of the two whole or half samples nearest.
#[inline(always)]
pub(crate) fn luma_quarter(
    src: Src<'_>,
    fractions: (i32, i32),
    wh: (usize, usize),
    out: &mut [u8; 256],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_ssse3() {
        return x86::luma_quarter(src, fractions, wh, out);
    }
    interp::quarter(src, fractions, wh, out);
}

/// Writes the luma samples at (`fx`, `fy`) quarters of a sample, not both 0, of a block `w` by
/// `h` straight to their place, `to` a plane, the first sample's place in it and the distance
/// between rows: what
/// [`luma_quarter`] and the half samples' filters make, for a block nothing else is mixed with.
/// Says whether it did. Where it didn't, for want of vector code or as the rows don't all lie in
/// the plane, nothing was written there. `room` is for samples made on the way.
#[inline(always)]
pub(crate) fn luma_put(
    src: Src<'_>,
    fractions: (i32, i32),
    wh: (usize, usize),
    to: (&mut [u8], usize, usize),
    room: &mut [u8; 256],
) -> bool {
    #[cfg(target_arch = "x86_64")]
    if x86::has_ssse3() {
        return x86::luma_put(src, fractions, wh, to, room);
    }
    let _ = (src, fractions, wh, to, room);
    false
}

/// [`luma_put`] for both chroma components, as [`chroma_pair`] predicts them, over the rows of
/// each plane from `at.0`, `at.1` apart.
#[inline(always)]
pub(crate) fn chroma_put(
    srcs: [Src<'_>; 2],
    eighths: (u16, u16),
    wh: (usize, usize),
    planes: [&mut [u8]; 2],
    at: (usize, usize),
) -> bool {
    #[cfg(target_arch = "x86_64")]
    if x86::has_ssse3() {
        return x86::chroma_put(srcs, eighths, wh, planes, at);
    }
    let _ = (srcs, eighths, wh, planes, at);
    false
}

/// The chroma prediction (8-266) of a block `w` (8, 4 or 2) by `h` (at most 8) from `src`, which
/// holds a column and row past it, with the bilinear filter's `weights` (each at most 64,
/// summing to 64), into `out` with rows 8 apart.
pub(crate) fn chroma_bilinear(
    src: Src<'_>,
    weights: [u16; 4],
    wh: (usize, usize),
    out: &mut [u8; 64],
) {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::chroma_bilinear(src, weights, wh, out);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::chroma_bilinear(src, weights, wh, out);
    }
    interp::chroma_twin(src, weights, wh, out);
}

/// The chroma predictions (8-266) of a block `w` (8, 4 or 2) by `h` (at most 8) of both
/// components, Cb then Cr, each as [`chroma_bilinear`] makes one, at `eighths` of a sample
/// across and down (each at most 7).
#[inline(always)]
pub(crate) fn chroma_pair(
    srcs: [Src<'_>; 2],
    eighths: (u16, u16),
    wh: (usize, usize),
    out: [&mut [u8; 64]; 2],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_ssse3() {
        return x86::chroma_pair(srcs, eighths, wh, out);
    }
    for (src, out) in srcs.into_iter().zip(out) {
        chroma_bilinear(src, interp::weights(eighths), wh, out);
    }
}
