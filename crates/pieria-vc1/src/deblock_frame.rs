//! The loop filter of interlaced frame pictures (clause 10.10.4): every edge is filtered
//! within one field's lines, horizontal edges first, and which edges a block has follows its
//! transform and whether its macroblock's luma blocks hold alternate lines (`FIELDTX`).

use crate::deblock::{Picture, segment};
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
            for mbx in 0..self.mb_w {
                self.horizontal(frame, mbx, mby);
            }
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

    /// Filters across a horizontal edge within one field: `row` is the frame line of the
    /// first sample below it, `x` its first column, `width` 8 or 16.
    fn across(&self, frame: &mut Frame, plane: usize, x: usize, row: usize, width: usize) {
        let (data, stride) = frame.plane_mut(plane);
        for part in 0..width / 4 {
            segment(
                data,
                row * stride + x + part * 4,
                stride * 2,
                1,
                self.pquant,
            );
        }
    }

    /// The horizontal edges of one macroblock (figures 153 and 155).
    fn horizontal(&self, frame: &mut Frame, mbx: usize, mby: usize) {
        let Some(mb) = self.mbs.get(mby * self.mb_w + mbx).copied() else {
            return;
        };
        let (x, y) = (mbx * 16, mby * 16);
        let joins = self.joins_below(mbx, mby);
        let above = mby > 0;
        for blk in 0..4 {
            let bx = x + (blk & 1) * 8;
            let inner = split(&mb, blk, false);
            if !mb.field_tx {
                // Frame blocks: the edge through the block's middle, then the one below it,
                // each for the top field's lines and then the bottom field's.
                let top = y + (blk >> 1) * 8;
                let reaches = if blk < 2 { above } else { joins };
                if inner && reaches {
                    self.across(frame, 0, bx, top + 4, 8);
                    self.across(frame, 0, bx, top + 5, 8);
                }
                if blk < 2 || joins {
                    self.across(frame, 0, bx, top + 8, 8);
                    self.across(frame, 0, bx, top + 9, 8);
                }
            } else {
                // Field blocks: blocks 0 and 1 are the top field's lines, 2 and 3 the bottom's.
                let parity = blk >> 1;
                if inner {
                    self.across(frame, 0, bx, y + 8 + parity, 8);
                }
                if joins {
                    self.across(frame, 0, bx, y + 16 + parity, 8);
                }
            }
        }
        let (cx, cy) = (mbx * 8, mby * 8);
        for blk in 4..6 {
            if above && joins && split(&mb, blk, false) {
                self.across(frame, blk - 3, cx, cy + 4, 8);
                self.across(frame, blk - 3, cx, cy + 5, 8);
            }
            if joins {
                self.across(frame, blk - 3, cx, cy + 8, 8);
                self.across(frame, blk - 3, cx, cy + 9, 8);
            }
        }
    }

    /// Filters across a vertical edge at column `x`, on four lines of one field from `row`.
    fn along(&self, frame: &mut Frame, plane: usize, x: usize, row: usize) {
        let (data, stride) = frame.plane_mut(plane);
        segment(data, row * stride + x, 1, stride * 2, self.pquant);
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
