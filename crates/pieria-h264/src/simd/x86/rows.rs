//! The rows a prediction's filter reads, more samples of each than it needs: where they lie in
//! the reference plane, checked once for the block to be there, or in a copy where the plane ends
//! sooner.

use crate::mc::interp::{ROWS, STRIDE, Src};
use crate::simd::window::Window;

/// `N` rows of `W` samples of a reference plane, or of a copy.
pub(super) type Rows<'a, const N: usize, const W: usize> = Window<'a, W, N, &'a [u8]>;

/// The rows of `src`, if the plane holds them.
#[inline(always)]
pub(super) fn held<const N: usize, const W: usize>(src: Src<'_>) -> Option<Rows<'_, N, W>> {
    Window::over(src.data, src.origin, src.stride)
}

/// Room for a copy of any block's rows.
pub(super) type Copy = [u8; ROWS * STRIDE];

/// The samples of `src` as far as the plane goes and zeros after them: a filter's last rows may
/// need fewer samples than it reads.
#[cold]
#[inline(never)]
pub(super) fn copied(src: Src<'_>) -> Copy {
    let mut copy = [0; ROWS * STRIDE];
    let mut lines = src.lines(0, 0);
    for row in copy.as_chunks_mut::<STRIDE>().0 {
        for (d, &s) in row.iter_mut().zip(lines.row()) {
            *d = s;
        }
    }
    copy
}

/// A copy as a source.
#[inline(always)]
pub(super) fn of_copy(copy: &Copy) -> Src<'_> {
    Src {
        data: copy,
        origin: 0,
        stride: STRIDE,
    }
}
