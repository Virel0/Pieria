//! Horizontal edges filtered in place: an edge's lines are columns of the plane, so the rows
//! across it (p3 to q3 for luma, p1 to q1 for chroma) are rows of the plane already, 16 lines
//! side by side. The vector code loads them from the plane into registers, filters them and
//! stores the rows that changed, through [`Window`]; the twins do the same by indexing the
//! slice.

use super::window::Window;
use super::{Edge, chroma_edge_twin, line, line_mut, luma_edge_twin};
use crate::sample::Sample;

#[cfg(target_arch = "aarch64")]
use super::aarch64::{self as arch, has_neon as has_vectors};
#[cfg(target_arch = "x86_64")]
use super::x86::{self as arch, has_sse2 as has_vectors};

/// Filters a horizontal luma edge in place: its 16 lines are columns of `plane`, the rows
/// across it `stride` apart, p3's from `first`, filtered with `e`. Says whether any line was
/// filtered; nothing is filtered where a row would pass the plane's end, or the rows would
/// overlap.
#[inline(always)]
pub(crate) fn luma_along(plane: &mut [u8], first: usize, stride: usize, e: &Edge) -> bool {
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    if has_vectors() {
        return Window::new(plane, first, stride).is_some_and(|mut w| arch::luma_along(&mut w, e));
    }
    luma_along_twin(plane, first, stride, e)
}

/// Filters a horizontal chroma edge of both components in place: its 8 lines are columns of
/// `cb` and of `cr`, the rows across it `stride` apart, p1's from `first`, filtered with `e`,
/// Cb's lines with its lanes 0 to 7 and Cr's with lanes 8 to 15. Says whether any line was
/// filtered; nothing is filtered where a row would pass the end of either plane, or the rows
/// would overlap.
#[inline(always)]
pub(crate) fn chroma_along(
    cb: &mut [u8],
    cr: &mut [u8],
    first: usize,
    stride: usize,
    e: &Edge,
) -> bool {
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    if has_vectors() {
        let windows = (
            Window::new(cb, first, stride),
            Window::new(cr, first, stride),
        );
        let (Some(mut cb), Some(mut cr)) = windows else {
            return false;
        };
        return arch::chroma_along(&mut cb, &mut cr, e);
    }
    chroma_along_twin(cb, cr, first, stride, e)
}

/// [`luma_along`] in plain Rust: the rows copied out, filtered by [`luma_edge_twin`], and p2 to
/// q2 written back. Its twin.
pub(crate) fn luma_along_twin<S: Sample>(
    plane: &mut [S],
    first: usize,
    stride: usize,
    e: &Edge,
) -> bool {
    let mut rows = [[S::default(); 16]; 8];
    for (k, row) in rows.iter_mut().enumerate() {
        let Some(run) = line(plane, first, stride, k) else {
            return false;
        };
        *row = *run;
    }
    if !luma_edge_twin(&mut rows, e) {
        return false;
    }
    for (k, row) in rows.iter().enumerate().take(7).skip(1) {
        if let Some(run) = line_mut(plane, first, stride, k) {
            *run = *row;
        }
    }
    true
}

/// [`chroma_along`] in plain Rust: each row of Cb beside the same row of Cr, filtered by
/// [`chroma_edge_twin`], and p0 and q0 written back to each. Its twin.
pub(crate) fn chroma_along_twin<S: Sample>(
    cb: &mut [S],
    cr: &mut [S],
    first: usize,
    stride: usize,
    e: &Edge,
) -> bool {
    let mut rows = [[S::default(); 16]; 4];
    for (k, row) in rows.iter_mut().enumerate() {
        let (Some(a), Some(b)) = (
            line::<S, 8>(cb, first, stride, k),
            line::<S, 8>(cr, first, stride, k),
        ) else {
            return false;
        };
        let (lo, hi) = row.split_at_mut(8);
        lo.copy_from_slice(a);
        hi.copy_from_slice(b);
    }
    if !chroma_edge_twin(&mut rows, e) {
        return false;
    }
    for (k, row) in rows.iter().enumerate().take(3).skip(1) {
        let (lo, hi) = row.split_at(8);
        for (plane, half) in [&mut *cb, &mut *cr].into_iter().zip([lo, hi]) {
            if let Some(run) = line_mut::<S, 8>(plane, first, stride, k) {
                run.copy_from_slice(half);
            }
        }
    }
    true
}
