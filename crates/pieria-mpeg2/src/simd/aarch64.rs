//! aarch64: NEON, which every aarch64 processor has, checked for at run time like every other
//! feature.

mod idct;
mod predict;

use super::Dest;
use crate::block::Block;
use crate::predict::{Target, View};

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
pub(super) unsafe fn lines<const W: usize>(
    src: &View<'_>,
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: &mut Target<'_>,
) {
    // SAFETY: the caller made sure the processor has NEON, all `width` is compiled for.
    unsafe { predict::width::<W>(src, x, y, flags, t) }
}

/// [`super::lines_pair`] with NEON.
///
/// # Safety
///
/// The processor must have NEON, as [`has_neon`] checks.
#[inline]
pub(super) unsafe fn lines_pair(
    src: [&View<'_>; 2],
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: [&mut Target<'_>; 2],
) {
    // SAFETY: the caller made sure the processor has NEON, all `width_pair` is compiled for.
    unsafe { predict::width_pair(src, x, y, flags, t) }
}
