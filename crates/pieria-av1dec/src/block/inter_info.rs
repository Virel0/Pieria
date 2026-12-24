//! The mode info of a block of an inter frame (5.11.18 to 5.11.23, 5.11.27 to 5.11.29): its
//! segment, whether it is inter, and for an inter block its mode, its place in the stack of
//! candidate vectors, its motion mode, how two predictions are joined, and its filters.

use pieria_av1_tables::{COMPOUND_MODE_CTX_MAP, SIZE_GROUP, WEDGE_BITS};

use super::Block;
use crate::cdf;
use crate::consts::{block, block_height, block_width, imode, refs, seg};
use crate::ec::Symbols;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::{at, idx};

/// `interpolation_filter` when blocks choose their own: `SWITCHABLE`.
const SWITCHABLE: u8 = 4;
/// Motion modes.
pub(crate) const OBMC: u8 = 1;
pub(crate) const LOCALWARP: u8 = 2;
/// Compound types.
pub(crate) mod compound {
    pub(crate) const WEDGE: u8 = 0;
    pub(crate) const DIFFWTD: u8 = 1;
    pub(crate) const AVERAGE: u8 = 2;
    pub(crate) const INTRA: u8 = 3;
    pub(crate) const DISTANCE: u8 = 4;
}

impl<S: Symbols> Tile<'_, S> {
    /// `inter_frame_mode_info( )`.
    pub(crate) fn inter_frame_mode_info(&mut self, b: &mut Block) {
        let none = [refs::INTRA, refs::NONE];
        b.left_ref = if b.avail_l {
            self.mi(b.row, b.col - 1).ref_frame
        } else {
            none
        };
        b.above_ref = if b.avail_u {
            self.mi(b.row - 1, b.col).ref_frame
        } else {
            none
        };
        b.skip = false;
        self.inter_segment_id(b, true);
        self.read_skip_mode(b);
        if b.skip_mode {
            b.skip = true;
        } else {
            self.read_skip(b);
        }
        if !self.f.hdr.segmentation.seg_id_pre_skip {
            self.inter_segment_id(b, false);
        }
        b.lossless = self.f.lossless(b.segment_id);
        self.read_cdef(b);
        self.read_delta_qindex(b);
        self.read_delta_lf(b);
        self.read_deltas = false;
        self.read_is_inter(b);
        if b.is_inter {
            self.inter_block_mode_info(b);
        } else {
            b.ref_frame = none;
            b.y_mode = self.read(cdf::Y_MODE, idx(&SIZE_GROUP, b.size));
            self.intra_modes_after_y(b);
        }
    }

    /// `read_skip_mode( )`.
    fn read_skip_mode(&mut self, b: &mut Block) {
        let f = &self.f;
        let by_segment = [seg::SKIP, seg::REF_FRAME, seg::GLOBALMV]
            .iter()
            .any(|&feature| f.seg_feature(b.segment_id, feature));
        if by_segment
            || !f.hdr.skip_mode_present
            || block_width(b.size) < 8
            || block_height(b.size) < 8
        {
            b.skip_mode = false;
            return;
        }
        let mut ctx = 0;
        if b.avail_u {
            ctx += usize::from(self.mi(b.row - 1, b.col).skip_mode);
        }
        if b.avail_l {
            ctx += usize::from(self.mi(b.row, b.col - 1).skip_mode);
        }
        b.skip_mode = self.read(cdf::SKIP_MODE, ctx) == 1;
        self.to.tools.hit_if(b.skip_mode, Tool::SkipMode);
    }

    /// `read_is_inter( )`.
    fn read_is_inter(&mut self, b: &mut Block) {
        b.is_inter = if b.skip_mode {
            true
        } else if self.f.seg_feature(b.segment_id, seg::REF_FRAME) {
            self.f.seg_data(b.segment_id, seg::REF_FRAME) != i32::from(refs::INTRA)
        } else if self.f.seg_feature(b.segment_id, seg::GLOBALMV) {
            true
        } else {
            let (above, left) = (b.above_intra(), b.left_intra());
            let ctx = match (b.avail_u, b.avail_l) {
                (true, true) if above && left => 3,
                (true, true) => usize::from(above || left),
                (true, false) => 2 * usize::from(above),
                (false, true) => 2 * usize::from(left),
                (false, false) => 0,
            };
            self.read(cdf::IS_INTER, ctx) == 1
        };
    }

    /// `YMode` of an inter block, read by whether it has one reference frame or two.
    fn read_inter_mode(&mut self, b: &Block, compound: bool) -> usize {
        let st = &b.stack;
        if b.skip_mode {
            imode::NEAREST_NEARESTMV
        } else if self.f.seg_feature(b.segment_id, seg::SKIP)
            || self.f.seg_feature(b.segment_id, seg::GLOBALMV)
        {
            imode::GLOBALMV
        } else if compound {
            let ctx = idx(
                &COMPOUND_MODE_CTX_MAP,
                (st.ref_mv_ctx >> 1) * 5 + st.new_mv_ctx.min(4),
            );
            imode::NEAREST_NEARESTMV + self.read(cdf::COMPOUND_MODE, ctx)
        } else if self.read(cdf::NEW_MV, st.new_mv_ctx) == 0 {
            imode::NEWMV
        } else if self.read(cdf::ZERO_MV, st.zero_mv_ctx) == 0 {
            imode::GLOBALMV
        } else if self.read(cdf::REF_MV, st.ref_mv_ctx) == 0 {
            imode::NEARESTMV
        } else {
            imode::NEARMV
        }
    }

    /// `RefMvIdx`: which candidate of the stack the block's vectors are predicted from.
    fn read_ref_mv_idx(&mut self, b: &Block) -> usize {
        let has_nearmv = matches!(
            b.y_mode,
            imode::NEARMV | imode::NEAR_NEARMV | imode::NEAR_NEWMV | imode::NEW_NEARMV
        );
        let first = if matches!(b.y_mode, imode::NEWMV | imode::NEW_NEWMV) {
            0
        } else if has_nearmv {
            1
        } else {
            return 0;
        };
        let mut ref_mv_idx = first;
        for i in first..first + 2 {
            if b.stack.found > i + 1 {
                let ctx = usize::from(at(&b.stack.drl_ctx, i));
                if self.read(cdf::DRL_MODE, ctx) == 0 {
                    return i;
                }
                ref_mv_idx = i + 1;
            }
        }
        self.to.tools.hit_if(ref_mv_idx > first, Tool::Drl);
        ref_mv_idx
    }

    /// `inter_block_mode_info( )`.
    fn inter_block_mode_info(&mut self, b: &mut Block) {
        b.palette_size = [0; 2];
        self.read_ref_frames(b);
        let compound = b.ref_frame[1] > refs::INTRA;
        self.find_mv_stack(b);
        b.y_mode = self.read_inter_mode(b, compound);
        b.ref_mv_idx = self.read_ref_mv_idx(b);
        self.assign_mv(b, compound);
        self.read_interintra_mode(b, compound);
        self.read_motion_mode(b, compound);
        self.read_compound_type(b, compound);
        let hdr = self.f.hdr;
        if hdr.interpolation_filter == SWITCHABLE {
            let dual = self.f.seq.enable_dual_filter;
            for dir in 0..if dual { 2 } else { 1 } {
                let filter = if self.needs_interp_filter(b) {
                    let ctx = self.interp_filter_ctx(b, dir);
                    self.read(cdf::INTERP_FILTER, ctx) as u8
                } else {
                    0
                };
                if let Some(slot) = b.interp_filter.get_mut(dir) {
                    *slot = filter;
                }
            }
            if !dual {
                b.interp_filter[1] = b.interp_filter[0];
            }
        } else {
            b.interp_filter = [hdr.interpolation_filter; 2];
        }
    }

    /// `needs_interp_filter( )`.
    fn needs_interp_filter(&self, b: &Block) -> bool {
        let large = block_width(b.size).min(block_height(b.size)) >= 8;
        let translation = |list: usize| self.f.gm_type(at(&b.ref_frame, list)) == 1;
        if b.skip_mode || b.motion_mode == LOCALWARP {
            false
        } else if large && b.y_mode == imode::GLOBALMV {
            translation(0)
        } else if large && b.y_mode == imode::GLOBAL_GLOBALMV {
            translation(0) || translation(1)
        } else {
            true
        }
    }

    /// The context of `interp_filter` for direction `dir` (8.3.2).
    fn interp_filter_ctx(&self, b: &Block, dir: usize) -> usize {
        let ctx = ((dir & 1) * 2 + usize::from(b.ref_frame[1] > refs::INTRA)) * 4;
        let kind = |avail: bool, row: usize, col: usize| {
            if !avail {
                return 3;
            }
            let mi = self.mi(row, col);
            if mi.ref_frame.contains(&b.ref_frame[0]) {
                usize::from(at(&mi.interp_filter, dir))
            } else {
                3
            }
        };
        let left = kind(b.avail_l, b.row, b.col.wrapping_sub(1));
        let above = kind(b.avail_u, b.row.wrapping_sub(1), b.col);
        ctx + if left == above {
            left
        } else if left == 3 {
            above
        } else if above == 3 {
            left
        } else {
            3
        }
    }

    /// `read_interintra_mode( isCompound )`.
    fn read_interintra_mode(&mut self, b: &mut Block, compound: bool) {
        b.interintra = false;
        if b.skip_mode
            || !self.f.seq.enable_interintra_compound
            || compound
            || !(block::B8X8..=block::B32X32).contains(&b.size)
        {
            return;
        }
        let ctx = idx(&SIZE_GROUP, b.size) - 1;
        b.interintra = self.read(cdf::INTER_INTRA, ctx) == 1;
        if b.interintra {
            self.to.tools.hit(Tool::InterIntra);
            b.interintra_mode = self.read(cdf::INTER_INTRA_MODE, ctx);
            b.ref_frame[1] = refs::INTRA;
            (b.angle_delta_y, b.angle_delta_uv, b.use_filter_intra) = (0, 0, false);
            b.wedge_interintra = self.read(cdf::WEDGE_INTER_INTRA, b.size) == 1;
            if b.wedge_interintra {
                b.wedge_index = self.read(cdf::WEDGE_INDEX, b.size);
                b.wedge_sign = false;
            }
        }
    }

    /// `read_motion_mode( isCompound )`.
    fn read_motion_mode(&mut self, b: &mut Block, compound: bool) {
        let hdr = self.f.hdr;
        b.motion_mode = 0;
        if b.skip_mode
            || !hdr.is_motion_mode_switchable
            || block_width(b.size).min(block_height(b.size)) < 8
        {
            return;
        }
        let global = matches!(b.y_mode, imode::GLOBALMV | imode::GLOBAL_GLOBALMV);
        if !hdr.force_integer_mv && global && self.f.gm_type(b.ref_frame[0]) > 1 {
            return;
        }
        if compound || b.ref_frame[1] == refs::INTRA || !self.has_overlappable_candidates(b) {
            return;
        }
        b.warp = self.find_warp_samples(b);
        if hdr.force_integer_mv
            || b.warp.count == 0
            || !hdr.allow_warped_motion
            || self.f.is_scaled(b.ref_frame[0])
        {
            b.motion_mode = self.read(cdf::USE_OBMC, b.size) as u8;
        } else {
            b.motion_mode = self.read(cdf::MOTION_MODE, b.size) as u8;
        }
        self.to.tools.hit_if(b.motion_mode == OBMC, Tool::Obmc);
        self.to
            .tools
            .hit_if(b.motion_mode == LOCALWARP, Tool::LocalWarp);
    }

    /// The context of `comp_group_idx`, or with `distance` that of `compound_idx` (8.3.2).
    fn compound_idx_ctx(&self, b: &Block, distance: Option<usize>) -> usize {
        let mut ctx = distance.unwrap_or(0);
        let alt_weight = if distance.is_some() { 1 } else { 3 };
        let mut side = |avail: bool, single: bool, reference: i8, row: usize, col: usize| {
            if !avail {
                return;
            }
            if !single {
                let mi = self.mi(row, col);
                ctx += usize::from(if distance.is_some() {
                    mi.compound_idx
                } else {
                    mi.comp_group_idx
                });
            } else if reference == refs::ALTREF {
                ctx += alt_weight;
            }
        };
        side(
            b.avail_u,
            b.above_single(),
            b.above_ref[0],
            b.row.wrapping_sub(1),
            b.col,
        );
        side(
            b.avail_l,
            b.left_single(),
            b.left_ref[0],
            b.row,
            b.col.wrapping_sub(1),
        );
        ctx.min(5)
    }

    /// `read_compound_type( isCompound )`.
    fn read_compound_type(&mut self, b: &mut Block, compound: bool) {
        (b.comp_group_idx, b.compound_idx) = (0, 1);
        if b.skip_mode || !compound {
            b.compound_type = match (b.interintra, b.wedge_interintra) {
                _ if b.skip_mode => compound::AVERAGE,
                (true, true) => compound::WEDGE,
                (true, false) => compound::INTRA,
                (false, _) => compound::AVERAGE,
            };
            return;
        }
        let seq = self.f.seq;
        if seq.enable_masked_compound {
            let ctx = self.compound_idx_ctx(b, None);
            b.comp_group_idx = self.read(cdf::COMP_GROUP_IDX, ctx) as u8;
        }
        if b.comp_group_idx == 0 {
            b.compound_type = compound::AVERAGE;
            if seq.enable_jnt_comp {
                let fwd = self.f.distance_to(b.ref_frame[0]).abs();
                let back = self.f.distance_to(b.ref_frame[1]).abs();
                let ctx = self.compound_idx_ctx(b, Some(if fwd == back { 3 } else { 0 }));
                b.compound_idx = self.read(cdf::COMPOUND_IDX, ctx) as u8;
                if b.compound_idx == 0 {
                    b.compound_type = compound::DISTANCE;
                }
            }
        } else if at(&WEDGE_BITS, b.size) == 0 {
            b.compound_type = compound::DIFFWTD;
        } else {
            b.compound_type = self.read(cdf::COMPOUND_TYPE, b.size) as u8;
        }
        if b.compound_type == compound::WEDGE {
            b.wedge_index = self.read(cdf::WEDGE_INDEX, b.size);
            b.wedge_sign = self.sym.literal(1) == 1;
        } else if b.compound_type == compound::DIFFWTD {
            b.mask_type = self.sym.literal(1) == 1;
        }
    }
}
