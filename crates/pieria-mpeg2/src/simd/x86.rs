//! x86-64: SSE4.1, which some x86-64 processors lack, checked for at run time.

mod idct;
mod predict;
mod quarter;
mod stream;

use super::Dest;
use crate::block::Block;
use crate::predict::{Halves, Planes, PlanesMut, Target, View};
use crate::quarter::Quarter;

pub(super) use stream::fetch;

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
pub(super) unsafe fn lines<const W: usize, const DOWN: bool>(
    src: &View<'_>,
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: &mut Target<'_>,
) {
    // SAFETY: the caller made sure the processor has SSE4.1, all `width` is compiled for.
    unsafe { predict::width::<W, DOWN>(src, x, y, flags, t) }
}

/// [`super::lines_pair`] with SSE4.1.
///
/// # Safety
///
/// The processor must have SSE4.1, as [`has_sse41`] checks.
#[inline]
pub(super) unsafe fn lines_pair<const DOWN: bool>(
    src: [&View<'_>; 2],
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: [&mut Target<'_>; 2],
) {
    // SAFETY: the caller made sure the processor has SSE4.1, all `width_pair` is compiled for.
    unsafe { predict::width_pair::<DOWN>(src, x, y, flags, t) }
}

/// [`super::macroblock`] with SSE4.1.
///
/// # Safety
///
/// The processor must have SSE4.1, as [`has_sse41`] checks.
#[inline]
pub(super) unsafe fn macroblock(src: &Planes<'_>, by: Halves, to: &mut PlanesMut<'_>) -> bool {
    // SAFETY: the caller made sure the processor has SSE4.1, all `macroblock` is compiled for.
    unsafe {
        if by.down {
            predict::macroblock::<true>(src, by, to)
        } else {
            predict::macroblock::<false>(src, by, to)
        }
    }
}

/// [`super::quarter`] with SSE4.1.
///
/// # Safety
///
/// The processor must have SSE4.1, as [`has_sse41`] checks.
#[inline]
pub(super) unsafe fn quarter<const W: usize>(
    src: &View<'_>,
    at: (usize, usize),
    by: Quarter,
    t: &mut Target<'_>,
) {
    // SAFETY: the caller made sure the processor has SSE4.1, all `quarter::predict` is compiled
    // for.
    unsafe { quarter::predict::<W>(src, at, by, t) }
}

/// [`super::stream`] with SSE4.1.
///
/// # Safety
///
/// The processor must have SSE4.1, as [`has_sse41`] checks.
#[inline]
pub(super) unsafe fn stream<const W: usize>(from: &[[u8; W]], to: &mut [u8], stride: usize) {
    // SAFETY: the caller made sure the processor has SSE4.1, all `stream` is compiled for.
    unsafe { stream::stream(from, to, stride) }
}
