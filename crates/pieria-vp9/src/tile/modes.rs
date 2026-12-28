//! A block's mode info (6.4.5 to 6.4.16): its segment, whether it is skipped, its transform
//! size, and its intra modes or its inter mode, filter and motion vectors.

use pieria_headers::vp9::{SEG_LVL_REF_FRAME, SEG_LVL_SKIP, SWITCHABLE};

use super::{BLOCK_8X8, Tile};
use crate::boolean::Bits;
use crate::compressed::TX_MODE_SELECT;
use crate::grid::Mi;
use crate::tables::probs::{KF_UV_MODE_PROBS, KF_Y_MODE_PROBS};
use crate::tables::sizes as t;
use crate::trees;
use crate::util::{at, bump_at, idx, row};

/// `DC_PRED`.
const DC_PRED: u8 = 0;
/// `NEARESTMV`, `NEARMV`, `ZEROMV` and `NEWMV`.
pub(crate) const NEARESTMV: u8 = 10;
pub(crate) const NEARMV: u8 = 11;
pub(crate) const ZEROMV: u8 = 12;
pub(crate) const NEWMV: u8 = 13;

impl<D: Bits> Tile<'_, D> {
    /// `intra_frame_mode_info( )` (6.4.6).
    pub(super) fn intra_frame_mode_info(&mut self) {
        let seg = &self.f.hdr.segmentation;
        if seg.enabled && seg.update_map {
            self.b.mi.segment_id = self.d.tree(&trees::SEGMENT, &seg.tree_probs);
        }
        self.read_skip();
        self.read_tx_size(true);
        let (above, left) = (self.b.above, self.b.left);
        let above = above.map_or([DC_PRED; 4], |m| m.sub_modes);
        let left = left.map_or([DC_PRED; 4], |m| m.sub_modes);
        let kf_mode = |tile: &mut Self, above: u8, left: u8| {
            let probs = row(row(&KF_Y_MODE_PROBS, usize::from(above)), usize::from(left));
            tile.d.tree(&trees::INTRA_MODE, probs)
        };
        if self.b.size >= BLOCK_8X8 {
            let mode = kf_mode(self, above[2], left[1]);
            self.b.mi.y_mode = mode;
            self.b.mi.sub_modes = [mode; 4];
        } else {
            let w = idx(&t::NUM_4X4_BLOCKS_WIDE_LOOKUP, self.b.size);
            let h = idx(&t::NUM_4X4_BLOCKS_HIGH_LOOKUP, self.b.size);
            for idy in (0..2).step_by(h) {
                for idx in (0..2).step_by(w) {
                    let sub = self.b.mi.sub_modes;
                    let a = if idy > 0 {
                        at(&sub, idx)
                    } else {
                        at(&above, 2 + idx)
                    };
                    let l = if idx > 0 {
                        at(&sub, idy * 2)
                    } else {
                        at(&left, 1 + idy * 2)
                    };
                    let mode = kf_mode(self, a, l);
                    self.set_sub_modes(idy, idx, [w, h], mode);
                }
            }
        }
        let probs = row(&KF_UV_MODE_PROBS, usize::from(self.b.mi.y_mode));
        self.b.mi.uv_mode = self.d.tree(&trees::INTRA_MODE, probs);
    }

    /// Sets the `sub_modes` a block of `w` by `h` 4x4 blocks at (`idx`, `idy`) covers, and
    /// `y_mode`.
    fn set_sub_modes(&mut self, idy: usize, idx: usize, [w, h]: [usize; 2], mode: u8) {
        for y2 in 0..h {
            for x2 in 0..w {
                if let Some(sub) = self.b.mi.sub_modes.get_mut((idy + y2) * 2 + idx + x2) {
                    *sub = mode;
                }
            }
        }
        self.b.mi.y_mode = mode;
    }

    /// `read_skip( )` (6.4.8).
    fn read_skip(&mut self) {
        if self.f.seg_active(self.b.mi.segment_id, SEG_LVL_SKIP) {
            self.b.mi.skip = true;
            return;
        }
        let skips = |m: Option<Mi>| usize::from(m.is_some_and(|m| m.skip));
        let ctx = skips(self.b.above) + skips(self.b.left);
        let skip = self.d.read(at(&self.f.probs.skip, ctx));
        bump_at(&mut self.counts.skip, ctx, usize::from(skip));
        self.b.mi.skip = skip;
    }

    /// `read_tx_size( allowSelect )` (6.4.10).
    fn read_tx_size(&mut self, allow_select: bool) {
        let f = self.f;
        let max = at(&t::MAX_TXSIZE_LOOKUP, self.b.size);
        if !(allow_select && f.modes.tx_mode == TX_MODE_SELECT && self.b.size >= BLOCK_8X8) {
            let biggest = at(&t::TX_MODE_TO_BIGGEST_TX_SIZE, usize::from(f.modes.tx_mode));
            self.b.mi.tx_size = max.min(biggest);
            return;
        }
        let size = |m: Option<Mi>| m.filter(|m| !m.skip).map(|m| m.tx_size);
        let (above, left) = (self.b.above, self.b.left);
        let mut a = size(above).unwrap_or(max);
        let mut l = size(left).unwrap_or(max);
        if left.is_none() {
            l = a;
        }
        if above.is_none() {
            a = l;
        }
        let ctx = usize::from(a + l > max);
        let (p, c) = (&f.probs, &mut *self.counts);
        self.b.mi.tx_size = match max {
            3 => {
                let size = self.d.tree(&trees::TX_SIZE_32, row(&p.tx32, ctx));
                bump_at(&mut c.tx32, ctx, usize::from(size));
                size
            }
            2 => {
                let size = self.d.tree(&trees::TX_SIZE_16, row(&p.tx16, ctx));
                bump_at(&mut c.tx16, ctx, usize::from(size));
                size
            }
            _ => {
                let size = self.d.tree(&trees::TX_SIZE_8, row(&p.tx8, ctx));
                bump_at(&mut c.tx8, ctx, usize::from(size));
                size
            }
        };
    }

    /// `get_segment_id( )` (6.4.14).
    fn predicted_segment(&self) -> u8 {
        let (f, b) = (self.f, &self.b);
        let xmis = (f.mi_cols - b.col).min(b.w8);
        let ymis = (f.mi_rows - b.row).min(b.h8);
        let mut seg = 7;
        for y in 0..ymis {
            let from = (b.row + y) * f.mi_cols + b.col;
            let ids = f.prev_segments.get(from..from + xmis).unwrap_or(&[0]);
            seg = ids.iter().fold(seg, |seg, &id| seg.min(id));
        }
        seg
    }

    /// `inter_segment_id( )` (6.4.12).
    fn inter_segment_id(&mut self) {
        let seg = &self.f.hdr.segmentation;
        if !seg.enabled {
            return;
        }
        let predicted = self.predicted_segment();
        if !seg.update_map {
            self.b.mi.segment_id = predicted;
            return;
        }
        if !seg.temporal_update {
            self.b.mi.segment_id = self.d.tree(&trees::SEGMENT, &seg.tree_probs);
            return;
        }
        let (x, y) = (self.b.col - self.cells.start, self.b.row & 7);
        let ctx = at(&self.left.seg_pred, y) + at(&self.above.seg_pred, x);
        let is_predicted = self.d.read(at(&seg.pred_probs, usize::from(ctx)));
        self.b.mi.segment_id = if is_predicted {
            predicted
        } else {
            self.d.tree(&trees::SEGMENT, &seg.tree_probs)
        };
        Self::set(
            &mut self.above.seg_pred,
            x,
            self.b.w8,
            u8::from(is_predicted),
        );
        Self::set(
            &mut self.left.seg_pred,
            y,
            self.b.h8,
            u8::from(is_predicted),
        );
    }

    /// `read_is_inter( )` (6.4.13), with the context of 9.3.2.
    fn read_is_inter(&mut self) -> bool {
        let segment = self.b.mi.segment_id;
        if self.f.seg_active(segment, SEG_LVL_REF_FRAME) {
            return self.f.seg_data(segment, SEG_LVL_REF_FRAME) != 0;
        }
        let intra = |m: Mi| usize::from(!m.is_inter());
        let ctx = match (self.b.above, self.b.left) {
            (Some(a), Some(l)) if intra(a) + intra(l) == 2 => 3,
            (Some(a), Some(l)) => intra(a) | intra(l),
            (Some(m), None) | (None, Some(m)) => 2 * intra(m),
            (None, None) => 0,
        };
        let is_inter = self.d.read(at(&self.f.probs.is_inter, ctx));
        bump_at(&mut self.counts.is_inter, ctx, usize::from(is_inter));
        is_inter
    }

    /// `inter_frame_mode_info( )` (6.4.11).
    pub(super) fn inter_frame_mode_info(&mut self) {
        self.inter_segment_id();
        self.read_skip();
        let is_inter = self.read_is_inter();
        self.read_tx_size(!self.b.mi.skip || !is_inter);
        if is_inter {
            self.inter_block_mode_info();
        } else {
            self.intra_block_mode_info();
        }
    }

    /// An intra mode of an inter frame, read with `y_mode_probs[ ctx ]` and counted.
    fn intra_mode(&mut self, ctx: usize) -> u8 {
        let mode = self
            .d
            .tree(&trees::INTRA_MODE, row(&self.f.probs.y_mode, ctx));
        bump_at(&mut self.counts.intra_mode, ctx, usize::from(mode));
        mode
    }

    /// `intra_block_mode_info( )` (6.4.15).
    fn intra_block_mode_info(&mut self) {
        if self.b.size >= BLOCK_8X8 {
            let mode = self.intra_mode(idx(&t::SIZE_GROUP_LOOKUP, self.b.size));
            self.b.mi.y_mode = mode;
            self.b.mi.sub_modes = [mode; 4];
        } else {
            let w = idx(&t::NUM_4X4_BLOCKS_WIDE_LOOKUP, self.b.size);
            let h = idx(&t::NUM_4X4_BLOCKS_HIGH_LOOKUP, self.b.size);
            for idy in (0..2).step_by(h) {
                for idx in (0..2).step_by(w) {
                    let mode = self.intra_mode(0);
                    self.set_sub_modes(idy, idx, [w, h], mode);
                }
            }
        }
        let ctx = usize::from(self.b.mi.y_mode);
        let mode = self
            .d
            .tree(&trees::INTRA_MODE, row(&self.f.probs.uv_mode, ctx));
        bump_at(&mut self.counts.uv_mode, ctx, usize::from(mode));
        self.b.mi.uv_mode = mode;
    }

    /// An `inter_mode`, read in the block's mode context and counted, as a `y_mode`.
    fn inter_mode(&mut self) -> u8 {
        let ctx = usize::from(self.b.mode_context);
        let mode = self
            .d
            .tree(&trees::INTER_MODE, row(&self.f.probs.inter_mode, ctx));
        bump_at(&mut self.counts.inter_mode, ctx, usize::from(mode));
        NEARESTMV + mode
    }

    /// `interp_filter`, with the context of 9.3.2.
    fn interp_filter(&mut self) -> u8 {
        let f = self.f;
        if f.hdr.interpolation_filter != SWITCHABLE {
            return f.hdr.interpolation_filter;
        }
        let of = |m: Option<Mi>| m.filter(Mi::is_inter).map_or(3, |m| m.interp_filter);
        let (left, above) = (of(self.b.left), of(self.b.above));
        let ctx = if left == above || above == 3 {
            left
        } else if left == 3 {
            above
        } else {
            3
        };
        let ctx = usize::from(ctx);
        let filter = self
            .d
            .tree(&trees::INTERP_FILTER, row(&f.probs.interp_filter, ctx));
        bump_at(&mut self.counts.interp_filter, ctx, usize::from(filter));
        filter
    }

    /// `inter_block_mode_info( )` (6.4.16).
    fn inter_block_mode_info(&mut self) {
        self.read_ref_frames();
        let refs = self.b.mi.ref_frame;
        self.find_mode_context();
        let compound = refs[1] > 0;
        if self.f.seg_active(self.b.mi.segment_id, SEG_LVL_SKIP) {
            self.b.mi.y_mode = ZEROMV;
        } else if self.b.size >= BLOCK_8X8 {
            self.b.mi.y_mode = self.inter_mode();
        }
        self.b.mi.interp_filter = self.interp_filter();
        // The candidates are looked for once the mode says how many of them it takes: no symbol
        // read before depends on them. Blocks smaller than 8 by 8 take the first alone, for
        // `NEWMV`, and look for the others themselves.
        let whole = self.b.size >= BLOCK_8X8;
        if !whole || self.b.mi.y_mode != ZEROMV {
            let wanted = 1 + usize::from(whole && self.b.mi.y_mode == NEARMV);
            for (j, &reference) in refs.iter().enumerate() {
                if reference > 0 {
                    let list = self.find_mv_refs(reference, None, wanted);
                    self.find_best_ref_mvs(j, list);
                }
            }
        }
        if whole {
            let mv = self.assign_mv(compound);
            self.b.mi.mv = mv;
            return;
        }
        let w = idx(&t::NUM_4X4_BLOCKS_WIDE_LOOKUP, self.b.size);
        let h = idx(&t::NUM_4X4_BLOCKS_HIGH_LOOKUP, self.b.size);
        for idy in (0..2).step_by(h) {
            for idx in (0..2).step_by(w) {
                self.b.mi.y_mode = self.inter_mode();
                if matches!(self.b.mi.y_mode, NEARESTMV | NEARMV) {
                    for j in 0..1 + usize::from(compound) {
                        self.append_sub8x8_mvs(idy * 2 + idx, j);
                    }
                }
                let mv = self.assign_mv(compound);
                for y2 in 0..h {
                    for x2 in 0..w {
                        if let Some(block) = self.b.sub_mvs.get_mut((idy + y2) * 2 + idx + x2) {
                            *block = mv;
                        }
                    }
                }
                self.b.mi.mv = mv;
            }
        }
    }
}
