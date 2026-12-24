//! Motion vector prediction (7.10.2): the stack of candidate vectors a block's own are
//! predicted from, gathered from the blocks around it and from the motion field, and the
//! contexts its inter modes are read with.

use crate::block::Block;
use crate::consts::{bh4, block_height, block_width, bw4, imode, refs};
use crate::ec::Symbols;
use crate::frame::{FrameCtx, Mv};
use crate::motion_field::NO_MV;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::{at, put, round2_signed};

mod extra;
mod warp_samples;

pub(crate) use warp_samples::WarpSamples;

/// `MAX_REF_MV_STACK_SIZE`, `REF_CAT_LEVEL`, `MV_BORDER` and `WARPEDMODEL_PREC_BITS`.
const STACK_SIZE: usize = 8;
const REF_CAT_LEVEL: u32 = 640;
const MV_BORDER: i32 = 128;
const WARPEDMODEL_PREC_BITS: u32 = 16;

/// What `find_mv_stack` leaves for a block: `RefStackMv` with its weights, `GlobalMvs`, and
/// the contexts.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MvStack {
    /// `RefStackMv`, `WeightStack` and `NumMvFound`.
    pub(crate) mvs: [[Mv; 2]; STACK_SIZE],
    pub(crate) weights: [u32; STACK_SIZE],
    pub(crate) found: usize,
    /// `GlobalMvs`.
    pub(crate) global: [Mv; 2],
    /// `NewMvCount` and `FoundMatch`.
    new_mvs: u32,
    found_match: bool,
    /// `NewMvContext`, `RefMvContext`, `ZeroMvContext` and `DrlCtxStack`.
    pub(crate) new_mv_ctx: usize,
    pub(crate) ref_mv_ctx: usize,
    pub(crate) zero_mv_ctx: usize,
    pub(crate) drl_ctx: [u8; STACK_SIZE],
}

impl MvStack {
    /// Adds `weight` to the candidate equal to `cand` in its first `lists` lists, or puts
    /// `cand` on the stack with it if there is room.
    fn add(&mut self, cand: [Mv; 2], lists: usize, weight: u32) {
        let same = |have: &[Mv; 2]| have.iter().zip(&cand).take(lists).all(|(a, b)| a == b);
        if let Some(i) = self.mvs.iter().take(self.found).position(same) {
            if let Some(w) = self.weights.get_mut(i) {
                *w += weight;
            }
        } else if self.found < STACK_SIZE {
            put(&mut self.mvs, self.found, cand);
            put(&mut self.weights, self.found, weight);
            self.found += 1;
        }
    }

    /// The sorting process: a stable sort of entries `start` to `end` by falling weight.
    fn sort(&mut self, start: usize, mut end: usize) {
        while end > start {
            let mut new_end = start;
            for i in start + 1..end {
                if at(&self.weights, i - 1) < at(&self.weights, i) {
                    self.weights.swap(i - 1, i);
                    self.mvs.swap(i - 1, i);
                    new_end = i;
                }
            }
            end = new_end;
        }
    }
}

/// `has_newmv( mode )`.
fn has_newmv(mode: usize) -> bool {
    matches!(
        mode,
        imode::NEWMV
            | imode::NEW_NEWMV
            | imode::NEAR_NEWMV
            | imode::NEW_NEARMV
            | imode::NEAREST_NEWMV
            | imode::NEW_NEARESTMV
    )
}

impl FrameCtx<'_> {
    /// The lower precision process: `mv` without the bits the frame's vectors don't have.
    pub(crate) fn lower_precision(&self, mv: Mv) -> Mv {
        if self.hdr.allow_high_precision_mv {
            return mv;
        }
        mv.map(|c| {
            let c = i32::from(c);
            let lowered = if self.hdr.force_integer_mv {
                let whole = ((c.abs() + 3) >> 3) << 3;
                if c > 0 { whole } else { -whole }
            } else if c & 1 == 1 {
                c - c.signum()
            } else {
                c
            };
            lowered as i16
        })
    }

    /// `GmType[ ref ]`: 0 identity, 1 translation, 2 rotation and zoom, 3 affine.
    pub(crate) fn gm_type(&self, reference: i8) -> u8 {
        at(&self.hdr.global_motion.gm_type, reference.max(0) as usize)
    }

    /// The setup global mv process: the vector the frame's global motion gives a block of
    /// `size` at (`row`, `col`) for `reference`.
    pub(crate) fn global_mv(&self, reference: i8, row: usize, col: usize, size: usize) -> Mv {
        let kind = self.gm_type(reference);
        if reference <= refs::INTRA || kind == 0 {
            return [0, 0];
        }
        let gm = at(&self.hdr.global_motion.gm_params, reference as usize).map(i64::from);
        let mv = if kind == 1 {
            [
                gm[0] >> (WARPEDMODEL_PREC_BITS - 3),
                gm[1] >> (WARPEDMODEL_PREC_BITS - 3),
            ]
        } else {
            let x = (col * 4 + block_width(size) / 2) as i64 - 1;
            let y = (row * 4 + block_height(size) / 2) as i64 - 1;
            let one = 1i64 << WARPEDMODEL_PREC_BITS;
            let xc = (gm[2] - one) * x + gm[3] * y + gm[0];
            let yc = gm[4] * x + (gm[5] - one) * y + gm[1];
            if self.hdr.allow_high_precision_mv {
                [yc, xc].map(|v| round2_signed(v, WARPEDMODEL_PREC_BITS - 3))
            } else {
                [yc, xc].map(|v| round2_signed(v, WARPEDMODEL_PREC_BITS - 2) * 2)
            }
        };
        self.lower_precision(mv.map(|v| v.clamp(-(1 << 14), 1 << 14) as i16))
    }
}

impl<S: Symbols> Tile<'_, S> {
    /// The add reference motion vector process, with the search stack processes under it:
    /// the candidate at (`row`, `col`), counted with `weight`.
    fn add_ref_mv(&self, b: &Block, st: &mut MvStack, row: usize, col: usize, weight: u32) {
        let cand = self.mi(row, col);
        if !cand.is_inter {
            return;
        }
        let mode = usize::from(cand.y_mode);
        let size = usize::from(cand.size);
        let global = matches!(mode, imode::GLOBALMV | imode::GLOBAL_GLOBALMV);
        let large = block_width(size).min(block_height(size)) >= 8;
        let compound = b.ref_frame[1] > refs::INTRA;
        if compound {
            if cand.ref_frame != b.ref_frame {
                return;
            }
            let mut mvs = cand.mv;
            for (list, mv) in mvs.iter_mut().enumerate() {
                if mode == imode::GLOBAL_GLOBALMV && self.f.gm_type(at(&b.ref_frame, list)) > 1 {
                    *mv = at(&st.global, list);
                }
                *mv = self.f.lower_precision(*mv);
            }
            st.found_match = true;
            st.add(mvs, 2, weight);
            st.new_mvs += u32::from(has_newmv(mode));
            return;
        }
        for list in 0..2 {
            if at(&cand.ref_frame, list) != b.ref_frame[0] {
                continue;
            }
            let mv = if global && self.f.gm_type(b.ref_frame[0]) > 1 && large {
                st.global[0]
            } else {
                at(&cand.mv, list)
            };
            st.new_mvs += u32::from(has_newmv(mode));
            st.found_match = true;
            st.add([self.f.lower_precision(mv), [0; 2]], 1, weight);
        }
    }

    /// The scan row process (`along_row`) or the scan col process: the candidates along the
    /// row `delta` above the block, or the column `delta` left of it.
    fn scan_line(&self, b: &Block, st: &mut MvStack, delta: i32, along_row: bool) {
        let (len4, limit) = if along_row {
            (b.w4, self.f.mi_cols - b.col)
        } else {
            (b.h4, self.f.mi_rows - b.row)
        };
        let end4 = len4.min(limit).min(16);
        let use_step16 = len4 >= 16;
        let far = delta.abs() > 1;
        let (mut delta, mut across) = (delta, 0i32);
        if far {
            // The row above the block above, or the column left of the block to the left,
            // is that of whole 8x8 blocks.
            let (pos_along, pos_across) = if along_row {
                (b.row, b.col)
            } else {
                (b.col, b.row)
            };
            delta += (pos_along & 1) as i32;
            across = 1 - (pos_across & 1) as i32;
        }
        let mut i = 0;
        while i < end4 {
            let (row, col) = if along_row {
                (
                    b.row as i64 + i64::from(delta),
                    b.col as i64 + i64::from(across) + i as i64,
                )
            } else {
                (
                    b.row as i64 + i64::from(across) + i as i64,
                    b.col as i64 + i64::from(delta),
                )
            };
            if !self.is_inside(row, col) {
                break;
            }
            let (row, col) = (row as usize, col as usize);
            let cand = usize::from(self.mi(row, col).size);
            let mut len = len4.min(if along_row { bw4(cand) } else { bh4(cand) });
            if far {
                len = len.max(2);
            }
            if use_step16 {
                len = len.max(4);
            }
            self.add_ref_mv(b, st, row, col, len as u32 * 2);
            i += len;
        }
    }

    /// The scan point process.
    fn scan_point(&self, b: &Block, st: &mut MvStack, delta_row: i64, delta_col: i64) {
        let (row, col) = (b.row as i64 + delta_row, b.col as i64 + delta_col);
        if self.is_inside(row, col) && self.mi(row as usize, col as usize).written {
            self.add_ref_mv(b, st, row as usize, col as usize, 4);
        }
    }

    /// The temporal sample process.
    fn add_tpl_ref_mv(&self, b: &Block, st: &mut MvStack, delta_row: i64, delta_col: i64) {
        let row = (b.row as i64 + delta_row) | 1;
        let col = (b.col as i64 + delta_col) | 1;
        if !self.is_inside(row, col) {
            return;
        }
        let (x8, y8) = (col as usize >> 1, row as usize >> 1);
        let here = delta_row == 0 && delta_col == 0;
        if here {
            st.zero_mv_ctx = 1;
        }
        let lists = 1 + usize::from(b.ref_frame[1] > refs::INTRA);
        let mut cand = [[0i16; 2]; 2];
        for (list, mv) in cand.iter_mut().enumerate().take(lists) {
            let field = self.f.motion_field(at(&b.ref_frame, list), x8, y8);
            if field[0] == NO_MV {
                return;
            }
            *mv = self.f.lower_precision(field);
        }
        if here {
            let far = cand.iter().zip(&st.global).take(lists).any(|(mv, global)| {
                (i32::from(mv[0]) - i32::from(global[0])).abs() >= 16
                    || (i32::from(mv[1]) - i32::from(global[1])).abs() >= 16
            });
            st.zero_mv_ctx = usize::from(far);
        }
        st.add(cand, lists, 2);
    }

    /// The temporal scan process.
    fn temporal_scan(&self, b: &Block, st: &mut MvStack) {
        let step_w = if b.w4 >= 16 { 4 } else { 2 };
        let step_h = if b.h4 >= 16 { 4 } else { 2 };
        for delta_row in (0..b.h4.min(16)).step_by(step_h) {
            for delta_col in (0..b.w4.min(16)).step_by(step_w) {
                self.add_tpl_ref_mv(b, st, delta_row as i64, delta_col as i64);
            }
        }
        let allow_extension = (2..16).contains(&b.h4) && (2..16).contains(&b.w4);
        if !allow_extension {
            return;
        }
        let (h, w) = (b.h4 as i64, b.w4 as i64);
        for (delta_row, delta_col) in [(h, -2), (h, w), (h - 2, w)] {
            // Within the same 64x64 block.
            let row = (b.row & 15) as i64 + delta_row;
            let col = (b.col & 15) as i64 + delta_col;
            if (0..16).contains(&row) && (0..16).contains(&col) {
                self.add_tpl_ref_mv(b, st, delta_row, delta_col);
            }
        }
    }

    /// `find_mv_stack( isCompound )`.
    pub(crate) fn find_mv_stack(&mut self, b: &mut Block) {
        let compound = b.ref_frame[1] > refs::INTRA;
        let mut st = MvStack::default();
        st.global[0] = self.f.global_mv(b.ref_frame[0], b.row, b.col, b.size);
        if compound {
            st.global[1] = self.f.global_mv(b.ref_frame[1], b.row, b.col, b.size);
        }
        self.scan_line(b, &mut st, -1, true);
        let mut found_above = std::mem::take(&mut st.found_match);
        self.scan_line(b, &mut st, -1, false);
        let mut found_left = std::mem::take(&mut st.found_match);
        if b.w4.max(b.h4) <= 16 {
            self.scan_point(b, &mut st, -1, b.w4 as i64);
        }
        found_above |= std::mem::take(&mut st.found_match);
        let close_matches = usize::from(found_above) + usize::from(found_left);
        let (num_nearest, num_new) = (st.found, st.new_mvs);
        for w in st.weights.iter_mut().take(num_nearest) {
            *w += REF_CAT_LEVEL;
        }
        st.zero_mv_ctx = 0;
        if self.f.hdr.use_ref_frame_mvs {
            self.temporal_scan(b, &mut st);
            self.to
                .tools
                .hit_if(st.found > num_nearest, Tool::MvTemporal);
        }
        self.scan_point(b, &mut st, -1, -1);
        found_above |= std::mem::take(&mut st.found_match);
        self.scan_line(b, &mut st, -3, true);
        found_above |= std::mem::take(&mut st.found_match);
        self.scan_line(b, &mut st, -3, false);
        found_left |= std::mem::take(&mut st.found_match);
        if b.h4 > 1 {
            self.scan_line(b, &mut st, -5, true);
        }
        found_above |= std::mem::take(&mut st.found_match);
        if b.w4 > 1 {
            self.scan_line(b, &mut st, -5, false);
        }
        found_left |= std::mem::take(&mut st.found_match);
        let total_matches = usize::from(found_above) + usize::from(found_left);
        st.sort(0, num_nearest);
        st.sort(num_nearest, st.found);
        if st.found < 2 {
            self.extra_search(b, &mut st);
            self.to.tools.hit(Tool::MvExtraSearch);
        }
        self.contexts_and_clamp(b, &mut st, close_matches, total_matches, num_new);
        b.stack = st;
    }

    /// The context and clamping process.
    fn contexts_and_clamp(
        &self,
        b: &Block,
        st: &mut MvStack,
        close: usize,
        total: usize,
        new: u32,
    ) {
        for i in 0..st.found {
            let mut z = 0;
            if i + 1 < st.found {
                let (w0, w1) = (at(&st.weights, i), at(&st.weights, i + 1));
                if w0 >= REF_CAT_LEVEL {
                    z = u8::from(w1 < REF_CAT_LEVEL);
                } else {
                    z = 2;
                }
            }
            put(&mut st.drl_ctx, i, z);
        }
        let lists = 1 + usize::from(b.ref_frame[1] > refs::INTRA);
        let (bw, bh) = (block_width(b.size) as i32, block_height(b.size) as i32);
        for pair in st.mvs.iter_mut().take(st.found) {
            for mv in pair.iter_mut().take(lists) {
                *mv = [
                    self.clamp_mv_row(b, i32::from(mv[0]), MV_BORDER + bh * 8) as i16,
                    self.clamp_mv_col(b, i32::from(mv[1]), MV_BORDER + bw * 8) as i16,
                ];
            }
        }
        let some_new = usize::from(new > 0);
        (st.new_mv_ctx, st.ref_mv_ctx) = match close {
            0 => (total.min(1), total),
            1 => (3 - some_new, 2 + total),
            _ => (5 - some_new, 5),
        };
    }

    /// `clamp_mv_row( mvec, border )`.
    pub(crate) fn clamp_mv_row(&self, b: &Block, mv: i32, border: i32) -> i32 {
        let to_top = -((b.row * 4) as i32 * 8);
        let to_bottom = (self.f.mi_rows as i32 - b.h4 as i32 - b.row as i32) * 4 * 8;
        mv.clamp(to_top - border, (to_bottom + border).max(to_top - border))
    }

    /// `clamp_mv_col( mvec, border )`.
    pub(crate) fn clamp_mv_col(&self, b: &Block, mv: i32, border: i32) -> i32 {
        let to_left = -((b.col * 4) as i32 * 8);
        let to_right = (self.f.mi_cols as i32 - b.w4 as i32 - b.col as i32) * 4 * 8;
        mv.clamp(to_left - border, (to_right + border).max(to_left - border))
    }
}

#[cfg(test)]
mod tests;
