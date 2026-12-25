//! The vector code beside its twins, for the `h264enc_simd` fuzz target to compare and the
//! `kernels` example to time (see `docs/decisions/simd.md`). Not part of the crate's interface.

use crate::interp::Halves;
use crate::simd;

/// An instruction set the processor can run.
#[derive(Debug, Clone, Copy)]
pub struct Set(simd::Level);

/// Every one of them, the twins' first.
pub fn sets() -> Vec<Set> {
    simd::sets().into_iter().map(Set).collect()
}

/// The sum of absolute differences of two blocks.
pub fn sad<const W: usize, const H: usize>(at: Set, a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    simd::sad(at.0, a, &b.each_ref())
}

/// The sum of their 4x4 transforms' differences.
pub fn satd<const W: usize, const H: usize>(at: Set, a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    simd::satd(at.0, a, b)
}

/// The same of a single 4x4 block.
pub fn satd_4x4(at: Set, a: &[[u8; 4]; 4], b: &[[u8; 4]; 4]) -> u32 {
    simd::satd_4x4(at.0, a, b)
}

/// The sum of their 8x8 transforms' differences.
pub fn satd_8x8<const W: usize, const H: usize>(
    at: Set,
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    simd::satd_8x8(at.0, a, b)
}

/// The samples at whole and half places around a block.
pub struct Planes(Halves);

impl Planes {
    /// The lines of the four planes that mean something for a block of `size`.
    pub fn used(&self, size: (usize, usize)) -> Vec<&[u8]> {
        let h = &self.0;
        [&h.whole, &h.across, &h.down, &h.centre]
            .into_iter()
            .flat_map(|plane| plane.iter().take(size.1 + 2))
            .filter_map(|line| line.get(..size.0 + 2))
            .collect()
    }
}

/// The samples around a block of `size`, 8 or 16 each way, from `lines`.
pub fn halves(at: Set, lines: &[[u8; 32]; 23], size: (usize, usize)) -> Planes {
    let mut out = Halves::NONE;
    simd::halves(at.0, lines, size, &mut out);
    Planes(out)
}

/// The 4x4 forward transform of a residual.
pub fn forward_4x4(at: Set, r: &[[i16; 4]; 4]) -> [i16; 16] {
    simd::forward_4x4(at.0, r)
}

/// The 8x8 forward transform of a residual.
pub fn forward_8x8(at: Set, r: &[[i16; 8]; 8]) -> [i16; 64] {
    simd::forward_8x8(at.0, r)
}

/// The levels of a block of 16 or 64: magnitudes times `by`, rounded by `rounding.0` and
/// shifted by `rounding.1`.
pub fn levels<const N: usize>(
    at: Set,
    w: &[i16; N],
    by: &[i16; N],
    rounding: (i32, u32),
) -> [i16; N] {
    simd::levels(at.0, w, by, rounding)
}
