//! CDEF over a superblock row of a luma plane held in samples of its own size: the blocks
//! `crate::cdef` filters, with its directions and strengths, read from the row's deblocked
//! samples and written into the frame. A block whose neighbours all lie in the frame goes
//! through the kernel of its samples' size; one at the frame's edge is gathered in 16
//! bits with its neighbours, those outside the frame marked, as `crate::cdef` gathers it.

use super::sample::{Rows, Sample};
use crate::cdef::{Cdef, Choices, Filter, direction_of, luma_strengths, skipped, taps};
use crate::deblock::Area;
use crate::frame::{Grid, SB4};
use crate::simd;

/// A superblock row's deblocked luma samples and those above and below it that its CDEF
/// reads: the samples from row `top` of the plane on.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deblocked<'a, T> {
    /// The samples, by rows from column `left`.
    pub(crate) rows: Rows<'a, T>,
    /// The first row held.
    pub(crate) top: usize,
    /// The first column held.
    pub(crate) left: usize,
}

impl<'a, T: Sample> Deblocked<'a, T> {
    /// The samples from column `x` of row `y` on; none above or left of the first held.
    #[inline]
    pub(crate) fn from(&self, x: usize, y: usize) -> &'a [T] {
        let (samples, stride) = self.rows;
        let at = y.checked_sub(self.top).zip(x.checked_sub(self.left));
        let at = at.filter(|(_, j)| *j < stride).map(|(i, j)| i * stride + j);
        at.and_then(|at| samples.get(at..)).unwrap_or(&[])
    }
}

/// Filters the luma blocks of the superblock row at 4 × 4 block row `first`, at the 4 × 4
/// block columns `columns`, from `input`, which holds them and the two samples around them
/// that the frame has: each block that is filtered is handed to `put` with the column and
/// row of its first sample.
#[inline(always)]
pub(crate) fn filter_row<T: Sample>(
    input: &Deblocked<'_, T>,
    (first, columns): (usize, std::ops::Range<usize>),
    grid: &Grid,
    area: Area,
    (cdef, choices): (&Cdef, &Choices),
    mut put: impl FnMut((usize, usize), &[[T; 8]; 8]),
) {
    let (w, h) = (area.mi_cols * 4, area.mi_rows * 4);
    let depth = T::DEPTH;
    for r in (first..(first + SB4).min(area.mi_rows)).step_by(2) {
        for c in (columns.start..columns.end.min(area.mi_cols)).step_by(2) {
            let Ok(idx) = usize::try_from(choices.at(r, c)) else {
                continue;
            };
            if skipped(grid, r, c) {
                continue;
            }
            let (x0, y0) = (c * 4, r * 4);
            let found = direction_of(|i| {
                let row = input.from(x0, y0 + i).first_chunk::<8>();
                let row = row.copied().unwrap_or([T::default(); 8]);
                row.map(|s| ((Into::<u16>::into(s) >> (depth - 8)) as i16) - 128)
            });
            let y = cdef.y.get(idx).copied().unwrap_or((0, 0));
            let f = luma_strengths(y, found.dir, found.var, cdef.damping, depth);
            let mut made = [[T::default(); 8]; 8];
            // A neighbour lies at most 2 samples away, each way.
            let inside = x0 >= 2 && y0 >= 2 && x0 + 10 <= w && y0 + 10 <= h;
            let done = match inside {
                true => {
                    let (taps, count) = taps(f, input.rows.1);
                    let taps = taps.get(..count).unwrap_or(&[]);
                    T::cdef(input.from(x0 - 2, y0 - 2), input.rows.1, taps, &mut made)
                }
                false => edged(input, (x0, y0), (w, h), f, &mut made),
            };
            if done {
                put((x0, y0), &made);
            }
        }
    }
}

/// [`filter_row`]'s filter for the block at `x0`, `y0` at an edge of the frame of `w` ×
/// `h` samples: the block and its neighbours gathered in a window of their own in 16 bits,
/// those outside the frame marked as gone.
fn edged<T: Sample>(
    input: &Deblocked<'_, T>,
    (x0, y0): (usize, usize),
    (w, h): (usize, usize),
    f: Filter,
    out: &mut [[T; 8]; 8],
) -> bool {
    const SIDE: usize = 12;
    if x0 + 8 > w || y0 + 8 > h {
        return false;
    }
    let mut window = [simd::cdef::GONE; SIDE * SIDE];
    for (i, line) in window.as_chunks_mut::<SIDE>().0.iter_mut().enumerate() {
        // Row `y0 - 2 + i`, from column `x0 - 2` on, as far as the frame goes.
        let Some(y) = (y0 + i).checked_sub(2).filter(|&y| y < h) else {
            continue;
        };
        let before = 2usize.saturating_sub(x0);
        let x = (x0 + before).saturating_sub(2);
        let row = input.from(x, y);
        let row = row.get(..(SIDE - before).min(w - x)).unwrap_or(&[]);
        for (d, &s) in line.iter_mut().skip(before).zip(row) {
            *d = s.into();
        }
    }
    let (taps, count) = taps(f, SIDE);
    let block = simd::cdef::Block {
        window: &window,
        stride: SIDE,
        own: 2 * SIDE + 2,
        n: 8,
    };
    let mut made = [[0u16; 8]; 8];
    let taps = taps.get(..count).unwrap_or(&[]);
    if !simd::cdef::filter_block_edged(simd::level(), &block, taps, &mut made) {
        return false;
    }
    for (line, from) in out.iter_mut().zip(&made) {
        for (d, &s) in line.iter_mut().zip(from) {
            *d = T::of(s);
        }
    }
    true
}
