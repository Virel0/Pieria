//! The rows a prediction's filter reads, 16 samples from each: taken from windows of the
//! reference plane that were checked to hold them all, once for the block, or a row at a time
//! where the plane ends sooner.

use crate::mc::interp::{Lines, Src};
use crate::simd::window::Window;

/// A block's rows of reference samples, asked for in order, each once.
pub(super) trait Rows {
    /// Row `i` from its first sample.
    fn low(&mut self, i: usize) -> [u8; 16];
    /// The row last asked for, from its ninth sample.
    fn high(&self) -> [u8; 16];
}

/// `N` rows known to lie in the plane, 24 samples of each where `WIDE`, else 16.
pub(super) struct Checked<'a, const N: usize, const WIDE: bool> {
    low: Window<'a, 16, N, &'a [u8]>,
    high: Window<'a, 16, N, &'a [u8]>,
    row: usize,
}

impl<'a, const N: usize, const WIDE: bool> Checked<'a, N, WIDE> {
    /// The rows of `src`, if the plane holds them.
    #[inline(always)]
    pub(super) fn of(src: Src<'a>) -> Option<Self> {
        let from = |at| Window::over(src.data, at, src.stride);
        let high = if WIDE { src.origin + 8 } else { src.origin };
        Some(Self {
            low: from(src.origin)?,
            high: from(high)?,
            row: 0,
        })
    }
}

impl<const N: usize, const WIDE: bool> Rows for Checked<'_, N, WIDE> {
    #[inline(always)]
    fn low(&mut self, i: usize) -> [u8; 16] {
        self.row = i;
        self.low.row(i)
    }

    #[inline(always)]
    fn high(&self) -> [u8; 16] {
        self.high.row(self.row)
    }
}

/// Rows cut from what is left of the plane, zeros past its end: a filter's last row in a
/// reference plane may need fewer than 16 samples at the plane's end.
pub(super) struct Cut<'a> {
    lines: Lines<'a>,
    row: &'a [u8],
}

impl<'a> Cut<'a> {
    /// The rows `lines` gives.
    pub(super) fn of(lines: Lines<'a>) -> Self {
        Self { lines, row: &[] }
    }
}

/// The first 16 samples of `row`, zeros past its end.
#[inline(always)]
fn first(row: &[u8]) -> [u8; 16] {
    if let Some(all) = row.first_chunk() {
        return *all;
    }
    let mut part = [0; 16];
    for (d, &s) in part.iter_mut().zip(row) {
        *d = s;
    }
    part
}

impl Rows for Cut<'_> {
    #[inline(always)]
    fn low(&mut self, _: usize) -> [u8; 16] {
        self.row = self.lines.row();
        first(self.row)
    }

    #[inline(always)]
    fn high(&self) -> [u8; 16] {
        first(self.row.get(8..).unwrap_or_default())
    }
}
