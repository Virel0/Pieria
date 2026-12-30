//! aarch64: NEON, which every aarch64 processor has, checked for at run time like every other
//! feature.

mod idct;
mod predict;
mod quarter;

use super::Dest;
use crate::block::Block;
use crate::predict::{Target, View};
use crate::quarter::Quarter;

/// Whether the processor has NEON, every instruction set the functions here are compiled
/// for.
pub(super) fn has_neon() -> bool {
    std::arch::is_aarch64_feature_detected!("neon")
}

/// [`super::idct_add`] with NEON.
///
/// # Safety
///
/// The processor must have NEON, as [`has_neon`] checks.
#[inline]
pub(super) unsafe fn idct_add(block: &Block, dest: &mut Dest<'_>) -> bool {
    // SAFETY: the caller made sure the processor has NEON, all `idct_add_neon` is compiled
    // for.
    unsafe { idct::idct_add_neon(block, dest) }
}

/// [`super::lines`] with NEON.
///
/// # Safety
///
/// The processor must have NEON, as [`has_neon`] checks.
#[inline]
pub(super) unsafe fn lines<const W: usize, const DOWN: bool>(
    src: &View<'_>,
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: &mut Target<'_>,
) {
    // SAFETY: the caller made sure the processor has NEON, all `width` is compiled for.
    unsafe { predict::width::<W, DOWN>(src, x, y, flags, t) }
}

/// [`super::lines_pair`] with NEON.
///
/// # Safety
///
/// The processor must have NEON, as [`has_neon`] checks.
#[inline]
pub(super) unsafe fn lines_pair<const DOWN: bool>(
    src: [&View<'_>; 2],
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: [&mut Target<'_>; 2],
) {
    // SAFETY: the caller made sure the processor has NEON, all `width_pair` is compiled for.
    unsafe { predict::width_pair::<DOWN>(src, x, y, flags, t) }
}

/// [`super::quarter`] with NEON.
///
/// # Safety
///
/// The processor must have NEON, as [`has_neon`] checks.
#[inline]
pub(super) unsafe fn quarter<const W: usize>(
    src: &View<'_>,
    at: (usize, usize),
    by: Quarter,
    t: &mut Target<'_>,
) {
    // SAFETY: the caller made sure the processor has NEON, all `quarter::predict` is compiled
    // for.
    unsafe { quarter::predict::<W>(src, at, by, t) }
}
