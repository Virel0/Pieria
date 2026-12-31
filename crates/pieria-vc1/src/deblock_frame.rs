//! The loop filter of interlaced frame pictures (clause 10.10.4): every edge is filtered
//! within one field's lines, horizontal edges first, and which edges a block has follows its
//! transform and whether its macroblock's luma blocks hold alternate lines (`FIELDTX`).

use crate::deblock::{Picture, edge_column, edge_row};
use crate::frame::Frame;
use crate::state::Mb;
use crate::tables::small::Transform;

/// Whether a block's transform splits it across (8 × 4 and 4 × 4) or down (4 × 8 and 4 × 4).
#[inline]
fn split(mb: &Mb, blk: usize, down: bool) -> bool {
    // A block without coefficients counts as 8 × 8.
    if mb.intra >> blk & 1 == 1 || mb.coded.get(blk).copied().unwrap_or(0) == 0 {
        return false;
    }
    match mb.transform.get(blk).copied().unwrap_or_default() {
        Transform::T4x4 => true,
        Transform::T8x4 => !down,
        Transform::T4x8 => down,
        Transform::T8x8 => false,
    }
}

impl Picture<'_> {
    /// Filters the picture in `frame` as an interlaced frame.
    pub(crate) fn filter_interlaced(&self, frame: &mut Frame) {
        for mby in 0..self.mb_h {
            self.horizontal(frame, mby);
        }
        for mby in 0..self.mb_h {
            for mbx in 0..self.mb_w {
                self.vertical(frame, mbx, mby);
            }
        }
    }

    /// Whether the macroblock below (`mbx`, `mby`) is in the picture and in the same slice.
    fn joins_below(&self, mbx: usize, mby: usize) -> bool {
        let below = self.mbs.get((mby + 1) * self.mb_w + mbx);
        mby + 1 < self.mb_h
            && below.map(|m| m.slice) == self.mbs.get(mby * self.mb_w + mbx).map(|m| m.slice)
    }

    /// The horizontal edges of one macroblock row (figures 153 and 155): each line an edge
    /// may lie above is filtered along the row, for the blocks that have an edge there. The
    /// lines go down each field in turn, as the edges of a macroblock do.
    fn horizontal(&self, frame: &mut Frame, mby: usize) {
        let w = self.mb_w;
        let row = self.mbs.get(mby * w..mby * w + w).unwrap_or_default();
        let above = mby > 0;
        let y = mby * 16;
        let (data, stride) = frame.plane_mut(0);
        // The line below each edge, counted from the macroblock's first.
        for line in [4, 5, 8, 9, 12, 13, 16, 17] {
            let at = (y + line) * stride;
            edge_row(data, at, stride * 2, w * 16, self.pquant, |seg| {
                let (mbx, column) = (seg / 4, (seg / 2) & 1);
                let Some(mb) = row.get(mbx) else {
                    return false;
                };
                let joins = self.joins_below(mbx, mby);
                match (mb.field_tx, line) {
                    (_, 16 | 17) => joins,
                    // Frame blocks: the edge through blocks 0 and 1, between the block
                    // rows, and through blocks 2 and 3.
                    (false, 4 | 5) => above && split(mb, column, false),
                    (false, 8 | 9) => true,
                    (false, _) => joins && split(mb, 2 + column, false),
                    // Field blocks: blocks 0 and 1 hold the top field's lines, 2 and 3 the
                    // bottom field's, each with one edge through its middle.
                    (true, 8) => split(mb, column, false),
                    (true, 9) => split(mb, 2 + column, false),
                    (true, _) => false,
                }
            });
        }
        let cy = mby * 8;
        for blk in 4..6 {
            let (data, stride) = frame.plane_mut(blk - 3);
            for line in [4, 5, 8, 9] {
                let at = (cy + line) * stride;
                edge_row(data, at, stride * 2, w * 8, self.pquant, |seg| {
                    let mbx = seg / 2;
                    let Some(mb) = row.get(mbx) else {
                        return false;
                    };
                    let joins = self.joins_below(mbx, mby);
                    joins && (line >= 8 || (above && split(mb, blk, false)))
                });
            }
        }
    }

    /// Filters across a vertical edge at column `x`, on four lines of one field from `row`.
    fn along(&self, frame: &mut Frame, plane: usize, x: usize, row: usize) {
        let (data, stride) = frame.plane_mut(plane);
        edge_column(data, row * stride + x, stride * 2, self.pquant);
    }

    /// The vertical edges of one macroblock (figures 154 and 156).
    fn vertical(&self, frame: &mut Frame, mbx: usize, mby: usize) {
        let Some(mb) = self.mbs.get(mby * self.mb_w + mbx).copied() else {
            return;
        };
        let (x, y) = (mbx * 16, mby * 16);
        let last = mbx + 1 == self.mb_w;
        for blk in 0..4 {
            let bx = x + (blk & 1) * 8;
            let inner = split(&mb, blk, true);
            // The block's lines: eight frame lines as two fields' four, or one field's eight
            // as two runs of four.
            let runs: [usize; 2] = if mb.field_tx {
                [y + (blk >> 1), y + (blk >> 1) + 8]
            } else {
                [y + (blk >> 1) * 8, y + (blk >> 1) * 8 + 1]
            };
            for (edge, wanted) in [(bx + 4, inner), (bx + 8, blk & 1 == 0 || !last)] {
                if wanted {
                    for row in runs {
                        self.along(frame, 0, edge, row);
                    }
                }
            }
        }
        let (cx, cy) = (mbx * 8, mby * 8);
        for blk in 4..6 {
            for (edge, wanted) in [(cx + 4, split(&mb, blk, true)), (cx + 8, !last)] {
                if wanted {
                    self.along(frame, blk - 3, edge, cy);
                    self.along(frame, blk - 3, edge, cy + 1);
                }
            }
        }
    }
}
