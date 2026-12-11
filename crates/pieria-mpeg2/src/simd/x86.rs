//! x86-64: SSE4.1, which some x86-64 processors lack, checked for at run time.

mod idct;
mod predict;

use super::Dest;
use crate::block::Block;
use crate::predict::{Target, View};

/// Whether the processor has SSE4.1, every instruction set the functions here are compiled
/// for.
pub(super) fn has_sse41() -> bool {
    std::arch::is_x86_feature_detected!("sse4.1")
}

/// [`super::idct_add`] with SSE4.1.
///
/// # Safety
///
/// The processor must have SSE4.1, as [`has_sse41`] checks.
#[inline]
pub(super) unsafe fn idct_add(block: &Block, dest: &mut Dest<'_>) -> bool {
    // SAFETY: the caller made sure the processor has SSE4.1, all `idct_add_sse41` is compiled
    // for.
    unsafe { idct::idct_add_sse41(block, dest) }
}

/// [`super::lines`] with SSE4.1.
///
/// # Safety
///
/// The processor must have SSE4.1, as [`has_sse41`] checks.
#[inline]
pub(super) unsafe fn lines<const W: usize>(
    src: &View<'_>,
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: &mut Target<'_>,
) {
    // SAFETY: the caller made sure the processor has SSE4.1, all `width` is compiled for.
    unsafe { predict::width::<W>(src, x, y, flags, t) }
}

/// [`super::lines_pair`] with SSE4.1.
///
/// # Safety
///
/// The processor must have SSE4.1, as [`has_sse41`] checks.
#[inline]
pub(super) unsafe fn lines_pair(
    src: [&View<'_>; 2],
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: [&mut Target<'_>; 2],
) {
    // SAFETY: the caller made sure the processor has SSE4.1, all `width_pair` is compiled for.
    unsafe { predict::width_pair(src, x, y, flags, t) }
}
