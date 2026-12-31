//! Overlap smoothing (clause 8.5): the edges between intra blocks are filtered across, on the
//! samples as the inverse transform gives them, before 128 is added and they are clamped. A
//! picture's intra blocks wait here a macroblock row at a time: a row's vertical edges are
//! filtered, then its horizontal ones and the one it shares with the row above, which is then
//! written to the frame.

use crate::frame::{Frame, Lines};
use crate::simd;
use crate::state::Mb;
use crate::transform::Block;

/// Two macroblock rows of intra samples for each plane: the row above and the current one.
#[derive(Debug, Default)]
pub(crate) struct Rows {
    /// `[plane][row]`, each `width` samples by 16 lines (luma) or 8.
    samples: [[Vec<i16>; 2]; 3],
    /// Which of the two is the current row.
    current: usize,
    mb_w: usize,
}

/// The core filter on the four samples across an edge; `odd` is whether the line along the
/// edge is an odd one, counting from 0, which swaps the two rounding values.
#[inline(always)]
fn filter(x: [i16; 4], odd: bool) -> [i16; 4] {
    let [x0, x1, x2, x3] = x.map(i32::from);
    let (r0, r1) = if odd { (3, 4) } else { (4, 3) };
    [
        ((7 * x0 + x3 + r0) >> 3) as i16,
        ((-x0 + 7 * x1 + x2 + x3 + r1) >> 3) as i16,
        ((x0 + x1 + 7 * x2 - x3 + r0) >> 3) as i16,
        ((x0 + 7 * x3 + r1) >> 3) as i16,
    ]
}

impl Rows {
    /// Readies the rows for a picture `mb_w` macroblocks wide.
    pub(crate) fn reset(&mut self, mb_w: usize) {
        self.mb_w = mb_w;
        self.current = 0;
        for (plane, rows) in self.samples.iter_mut().enumerate() {
            let size = if plane == 0 { mb_w * 256 } else { mb_w * 64 };
            for row in rows {
                row.clear();
                row.resize(size, 0);
            }
        }
    }

    /// The samples of plane `plane`'s row above (`false`) or current row (`true`), with the
    /// row's width.
    #[inline]
    fn row(&mut self, plane: usize, current: bool) -> (&mut [i16], usize) {
        let which = self.current ^ usize::from(!current);
        let width = if plane == 0 {
            self.mb_w * 16
        } else {
            self.mb_w * 8
        };
        let samples = self
            .samples
            .get_mut(plane)
            .and_then(|rows| rows.get_mut(which))
            .map(Vec::as_mut_slice)
            .unwrap_or_default();
        (samples, width)
    }

    /// Keeps intra block `blk` of macroblock `mbx` of the current row. A luma block of a
    /// macroblock whose blocks hold alternate lines (`field`) is kept on those lines, so that
    /// the row is laid out as the frame is.
    #[inline]
    pub(crate) fn store(&mut self, mbx: usize, blk: usize, block: &Block, field: bool) {
        let plane = blk.saturating_sub(3);
        let (x, y, step) = match blk {
            0..=3 if field => (mbx * 16 + (blk & 1) * 8, blk >> 1, 2),
            0..=3 => (mbx * 16 + (blk & 1) * 8, (blk >> 1) * 8, 1),
            _ => (mbx * 8, 0, 1),
        };
        let (samples, width) = self.row(plane, true);
        for (j, line) in block.as_chunks::<8>().0.iter().enumerate() {
            let start = (y + j * step) * width + x;
            if let Some(out) = samples.get_mut(start..start + 8) {
                out.copy_from_slice(line);
            }
        }
    }

    /// Filters across the vertical edge at column `x` of the current row of `plane`, lines
    /// `y` to `y + 8`.
    fn vertical(&mut self, plane: usize, x: usize, y: usize) {
        let (samples, width) = self.row(plane, true);
        for j in 0..8 {
            let at = (y + j) * width + x;
            if let Some(four) = samples
                .get_mut(at - 2..at + 2)
                .and_then(|s| s.first_chunk_mut::<4>())
            {
                *four = filter(*four, j % 2 == 1);
            }
        }
    }

    /// Filters across a horizontal edge at columns `x` to `x + 8` of `plane`: inside the
    /// current row above its line `y`, or for `y` 0 between the row above and the current.
    fn horizontal(&mut self, plane: usize, x: usize, y: usize) {
        let lines = if plane == 0 { 16 } else { 8 };
        for i in 0..8 {
            let mut four = [0i16; 4];
            for (k, v) in four.iter_mut().enumerate() {
                let (current, line) = if y + k >= 2 {
                    (true, y + k - 2)
                } else {
                    (false, lines + y + k - 2)
                };
                let (samples, width) = self.row(plane, current);
                *v = samples.get(line * width + x + i).copied().unwrap_or(0);
            }
            let out = filter(four, i % 2 == 1);
            for (k, v) in out.into_iter().enumerate() {
                let (current, line) = if y + k >= 2 {
                    (true, y + k - 2)
                } else {
                    (false, lines + y + k - 2)
                };
                let (samples, width) = self.row(plane, current);
                if let Some(s) = samples.get_mut(line * width + x + i) {
                    *s = v;
                }
            }
        }
    }

    /// Smooths the current row, `mbs`, and its edge with the row above, `above` (None at the
    /// top of a slice), writes the row above to `frame` and makes the current row the row
    /// above. `mby` is the current row's number; `across` is whether horizontal edges are
    /// smoothed too.
    pub(crate) fn finish_row(
        &mut self,
        mbs: &[Mb],
        above: Option<&[Mb]>,
        frame: &mut Frame,
        lines: Lines,
        mby: usize,
        across: bool,
    ) {
        let intra = |mb: &Mb, blk: usize| mb.intra >> blk & 1 == 1 && mb.overlap;
        // Vertical edges: inside each macroblock's luma, and between macroblocks.
        for (mbx, mb) in mbs.iter().enumerate() {
            for half in 0..2 {
                if intra(mb, half * 2) && intra(mb, half * 2 + 1) {
                    self.vertical(0, mbx * 16 + 8, half * 8);
                }
            }
            let Some(left) = mbx.checked_sub(1).and_then(|i| mbs.get(i)) else {
                continue;
            };
            for half in 0..2 {
                if intra(left, half * 2 + 1) && intra(mb, half * 2) {
                    self.vertical(0, mbx * 16, half * 8);
                }
            }
            for blk in 4..6 {
                if intra(left, blk) && intra(mb, blk) {
                    self.vertical(blk - 3, mbx * 8, 0);
                }
            }
        }
        // Horizontal edges: inside each macroblock's luma, and with the row above. An
        // interlaced frame picture has none smoothed (clause 10.9.2).
        for (mbx, mb) in mbs.iter().enumerate().filter(|_| across) {
            for half in 0..2 {
                if intra(mb, half) && intra(mb, half + 2) {
                    self.horizontal(0, mbx * 16 + half * 8, 8);
                }
            }
            let Some(up) = above.and_then(|a| a.get(mbx)) else {
                continue;
            };
            for half in 0..2 {
                if intra(up, half + 2) && intra(mb, half) {
                    self.horizontal(0, mbx * 16 + half * 8, 0);
                }
            }
            for blk in 4..6 {
                if intra(up, blk) && intra(mb, blk) {
                    self.horizontal(blk - 3, mbx * 8, 0);
                }
            }
        }
        if let (Some(above), Some(row)) = (above, mby.checked_sub(1)) {
            self.write(above, frame, lines, row, false);
        }
        self.current ^= 1;
    }

    /// Writes the intra blocks of the row above (after [`Rows::finish_row`], the picture's
    /// last decoded row), `mbs`, to `frame` as macroblock row `mby`.
    pub(crate) fn flush(&mut self, mbs: &[Mb], frame: &mut Frame, lines: Lines, mby: usize) {
        self.write(mbs, frame, lines, mby, false);
    }

    /// Writes the intra blocks of a row, 128 added and clamped.
    fn write(&mut self, mbs: &[Mb], frame: &mut Frame, lines: Lines, mby: usize, current: bool) {
        for (mbx, mb) in mbs.iter().enumerate() {
            for blk in (0..6usize).filter(|blk| mb.intra >> blk & 1 == 1) {
                let plane = blk.saturating_sub(3);
                let (x, y) = match blk {
                    0..=3 => (mbx * 16 + (blk & 1) * 8, (blk >> 1) * 8),
                    _ => (mbx * 8, 0),
                };
                let (samples, width) = self.row(plane, current);
                let mut block = [0i16; 64];
                for (j, line) in block.as_chunks_mut::<8>().0.iter_mut().enumerate() {
                    if let Some(s) = samples.get((y + j) * width + x..(y + j) * width + x + 8) {
                        line.copy_from_slice(s);
                    }
                }
                let (data, stride) = frame.plane_mut(plane);
                let top = if plane == 0 { mby * 16 } else { mby * 8 };
                let start = lines.at(top + y, stride) + x;
                simd::put(data, start, stride * lines.step, &block, 128);
            }
        }
    }
}

#[cfg(test)]
mod tests;
