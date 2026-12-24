//! Segment IDs (5.11.8 and 5.11.9).

use super::Block;
use crate::cdf;
use crate::ec::{Hint, Symbols};
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::at;

/// `neg_deinterleave( diff, ref, max )`.
fn neg_deinterleave(diff: i32, reference: i32, max: i32) -> i32 {
    if reference == 0 {
        return diff;
    }
    if reference >= max - 1 {
        return max - diff - 1;
    }
    let around = |diff: i32| {
        if diff & 1 == 1 {
            reference + ((diff + 1) >> 1)
        } else {
            reference - (diff >> 1)
        }
    };
    if 2 * reference < max {
        if diff <= 2 * reference {
            return around(diff);
        }
        diff
    } else {
        if diff <= 2 * (max - reference - 1) {
            return around(diff);
        }
        max - (diff + 1)
    }
}

impl<S: Symbols> Tile<'_, S> {
    /// `intra_segment_id( )`.
    pub(crate) fn intra_segment_id(&mut self, b: &mut Block) {
        b.segment_id = 0;
        if self.f.hdr.segmentation.segmentation_enabled {
            self.read_segment_id(b);
        }
        b.lossless = self.f.lossless(b.segment_id);
    }

    /// `get_segment_id( )`: the smallest segment the frame before had over the block.
    fn predicted_segment_id(&self, b: &Block) -> usize {
        let x_mis = (self.f.mi_cols - b.col).min(b.w4);
        let y_mis = (self.f.mi_rows - b.row).min(b.h4);
        let mut seg = 7;
        for y in 0..y_mis {
            for x in 0..x_mis {
                seg = seg.min(self.f.prev_segment(b.row + y, b.col + x));
            }
        }
        usize::from(seg)
    }

    /// Sets `AboveSegPredContext` and `LeftSegPredContext` over the block.
    fn set_seg_pred_context(&mut self, b: &Block, value: u8) {
        let c = &mut self.ctx;
        if let Some(part) = c.above_seg_pred.get_mut(b.col..b.col + b.w4) {
            part.fill(value);
        }
        if let Some(part) = c.left_seg_pred.get_mut(b.row..b.row + b.h4) {
            part.fill(value);
        }
    }

    /// `inter_segment_id( preSkip )`.
    pub(crate) fn inter_segment_id(&mut self, b: &mut Block, pre_skip: bool) {
        let seg = &self.f.hdr.segmentation;
        if !seg.segmentation_enabled {
            b.segment_id = 0;
            return;
        }
        let predicted = self.predicted_segment_id(b);
        if !seg.segmentation_update_map {
            b.segment_id = predicted;
            return;
        }
        if pre_skip && !seg.seg_id_pre_skip {
            b.segment_id = 0;
            return;
        }
        if !pre_skip && b.skip {
            self.set_seg_pred_context(b, 0);
            self.read_segment_id(b);
            return;
        }
        if seg.segmentation_temporal_update {
            let ctx = usize::from(at(&self.ctx.left_seg_pred, b.row))
                + usize::from(at(&self.ctx.above_seg_pred, b.col));
            let seg_id_predicted = self.read(cdf::SEGMENT_ID_PREDICTED, ctx) == 1;
            if seg_id_predicted {
                b.segment_id = predicted;
                self.to.tools.hit(Tool::SegmentPredicted);
            } else {
                self.read_segment_id(b);
            }
            self.set_seg_pred_context(b, u8::from(seg_id_predicted));
        } else {
            self.read_segment_id(b);
        }
    }

    /// `read_segment_id( )`.
    pub(crate) fn read_segment_id(&mut self, b: &mut Block) {
        let segment = |t: &Self, avail: bool, row: usize, col: usize| {
            if avail {
                i32::from(t.mi(row, col).segment_id)
            } else {
                -1
            }
        };
        let prev_ul = if b.avail_u && b.avail_l {
            segment(self, true, b.row - 1, b.col - 1)
        } else {
            -1
        };
        let prev_u = segment(self, b.avail_u, b.row.wrapping_sub(1), b.col);
        let prev_l = segment(self, b.avail_l, b.row, b.col.wrapping_sub(1));
        let pred = if prev_u == -1 {
            prev_l.max(0)
        } else if prev_l == -1 || prev_ul == prev_u {
            prev_u
        } else {
            prev_l
        };
        if b.skip {
            b.segment_id = pred as usize;
            return;
        }
        let ctx = if prev_ul < 0 {
            0
        } else if prev_ul == prev_u && prev_ul == prev_l {
            2
        } else if prev_ul == prev_u || prev_ul == prev_l || prev_u == prev_l {
            1
        } else {
            0
        };
        let max = i32::from(self.f.hdr.segmentation.last_active_seg_id) + 1;
        self.sym.hint(Hint::Below(max as usize));
        let read = self.read(cdf::SEGMENT_ID, ctx) as i32;
        // A conformant stream's segment is below `max`; a damaged one's is held there.
        b.segment_id = neg_deinterleave(read, pred, max).clamp(0, max - 1) as usize;
        self.to.tools.hit(Tool::Segment);
    }
}

#[cfg(test)]
mod tests {
    use super::neg_deinterleave;

    #[test]
    fn neg_deinterleave_is_a_permutation_for_every_reference() {
        for max in 1..=8 {
            for reference in 0..max {
                let mut seen = vec![false; max as usize];
                for diff in 0..max {
                    let id = neg_deinterleave(diff, reference, max);
                    assert!((0..max).contains(&id), "{diff} {reference} {max}");
                    assert!(!std::mem::replace(&mut seen[id as usize], true));
                }
                // The predicted segment costs the least.
                assert_eq!(neg_deinterleave(0, reference, max), reference);
            }
        }
    }
}
