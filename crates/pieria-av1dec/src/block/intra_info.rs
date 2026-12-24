//! The mode info of a block of an intra frame (5.11.7) and the syntax it shares with inter
//! frames: `skip`, the CDEF index, the quantizer and loop filter deltas, the intra modes with
//! their angles, chroma from luma's weights and filter intra.

use pieria_av1_tables::INTRA_MODE_CONTEXT;

use super::mv::some_intrabc_vector;
use super::{Block, compound};
use crate::cdf;
use crate::consts::{
    FRAME_LF_COUNT, MAX_LOOP_FILTER, block, block_height, block_width, mode, refs, seg,
    subsampled_size,
};
use crate::ec::{Hint, Symbols};
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::idx;

/// `DELTA_Q_SMALL` and `DELTA_LF_SMALL`.
const DELTA_SMALL: usize = 3;
/// The `BILINEAR` interpolation filter.
const BILINEAR: u8 = 3;
/// `MAX_ANGLE_DELTA`.
const MAX_ANGLE_DELTA: i32 = 3;

impl<S: Symbols> Tile<'_, S> {
    /// `intra_frame_mode_info( )`.
    pub(crate) fn intra_frame_mode_info(&mut self, b: &mut Block) {
        let pre_skip = self.f.hdr.segmentation.seg_id_pre_skip;
        b.skip = false;
        if pre_skip {
            self.intra_segment_id(b);
        }
        b.skip_mode = false;
        self.read_skip(b);
        if !pre_skip {
            self.intra_segment_id(b);
        }
        self.read_cdef(b);
        self.read_delta_qindex(b);
        self.read_delta_lf(b);
        self.read_deltas = false;
        b.ref_frame = [refs::INTRA, refs::NONE];
        if self.f.hdr.allow_intrabc {
            if self.sym.crafting() && some_intrabc_vector(&self.f, &self.at, b).is_none() {
                // A crafted stream copies only where there is something to copy from.
                self.sym.hint(Hint::Below(1));
            }
            b.use_intrabc = self.read(cdf::INTRABC, 0) == 1;
        }
        if b.use_intrabc {
            self.to.tools.hit(Tool::IntraBc);
            b.is_inter = true;
            (b.y_mode, b.uv_mode) = (mode::DC, mode::DC);
            (b.motion_mode, b.compound_type) = (0, compound::AVERAGE);
            b.palette_size = [0; 2];
            b.interp_filter = [BILINEAR; 2];
            self.find_mv_stack(b);
            self.assign_mv(b, false);
            return;
        }
        b.is_inter = false;
        let above = if b.avail_u {
            self.mi(b.row - 1, b.col).y_mode
        } else {
            0
        };
        let left = if b.avail_l {
            self.mi(b.row, b.col - 1).y_mode
        } else {
            0
        };
        let ctx = idx(&INTRA_MODE_CONTEXT, usize::from(above)) * 5
            + idx(&INTRA_MODE_CONTEXT, usize::from(left));
        b.y_mode = self.read(cdf::INTRA_FRAME_Y_MODE, ctx);
        self.intra_modes_after_y(b);
    }

    /// What follows `YMode` in an intra block of any frame: its angle, the chroma mode, the
    /// palettes and filter intra.
    pub(crate) fn intra_modes_after_y(&mut self, b: &mut Block) {
        b.angle_delta_y = self.angle_delta(b, b.y_mode);
        if b.has_chroma {
            b.uv_mode = self.read_uv_mode(b);
            if b.uv_mode == mode::UV_CFL {
                self.read_cfl_alphas(b);
            }
            b.angle_delta_uv = self.angle_delta(b, b.uv_mode);
        }
        b.palette_size = [0; 2];
        if b.size >= block::B8X8
            && block_width(b.size) <= 64
            && block_height(b.size) <= 64
            && self.f.hdr.allow_screen_content_tools
        {
            self.palette_mode_info(b);
        }
        self.filter_intra_mode_info(b);
    }

    /// `intra_angle_info_y( )` and `intra_angle_info_uv( )`: the angle delta of `mode`.
    fn angle_delta(&mut self, b: &Block, mode: usize) -> i32 {
        if b.size >= block::B8X8 && mode::directional(mode) {
            let delta = self.read(cdf::ANGLE_DELTA, mode - mode::V) as i32 - MAX_ANGLE_DELTA;
            self.to.tools.hit_if(delta != 0, Tool::AngleDelta);
            delta
        } else {
            0
        }
    }

    /// `uv_mode`, with the CDF array chosen by whether chroma from luma is allowed (8.3.2).
    fn read_uv_mode(&mut self, b: &Block) -> usize {
        let cfl_allowed = if b.lossless {
            subsampled_size(b.size, self.f.sub_x, self.f.sub_y) == block::B4X4
        } else {
            block_width(b.size).max(block_height(b.size)) <= 32
        };
        if cfl_allowed {
            self.read(cdf::UV_MODE_CFL_ALLOWED, b.y_mode)
        } else {
            self.read(cdf::UV_MODE_CFL_NOT_ALLOWED, b.y_mode)
        }
    }

    /// `read_cfl_alphas( )`.
    fn read_cfl_alphas(&mut self, b: &mut Block) {
        let signs = self.read(cdf::CFL_SIGN, 0) + 1;
        let (sign_u, sign_v) = (signs / 3, signs % 3);
        // CFL_SIGN_ZERO is 0, CFL_SIGN_NEG 1, CFL_SIGN_POS 2.
        let alpha = |t: &mut Self, sign: usize, other: usize| {
            if sign == 0 {
                return 0;
            }
            let value = 1 + t.read(cdf::CFL_ALPHA, (sign - 1) * 3 + other) as i32;
            if sign == 1 { -value } else { value }
        };
        b.cfl_alpha = [alpha(self, sign_u, sign_v), alpha(self, sign_v, sign_u)];
    }

    /// `filter_intra_mode_info( )`.
    fn filter_intra_mode_info(&mut self, b: &mut Block) {
        b.use_filter_intra = false;
        if self.f.seq.enable_filter_intra
            && b.y_mode == mode::DC
            && b.palette_size[0] == 0
            && block_width(b.size).max(block_height(b.size)) <= 32
        {
            b.use_filter_intra = self.read(cdf::FILTER_INTRA, b.size) == 1;
            if b.use_filter_intra {
                b.filter_intra_mode = self.read(cdf::FILTER_INTRA_MODE, 0);
            }
        }
    }

    /// `read_skip( )`.
    pub(crate) fn read_skip(&mut self, b: &mut Block) {
        if self.f.hdr.segmentation.seg_id_pre_skip && self.f.seg_feature(b.segment_id, seg::SKIP) {
            b.skip = true;
            return;
        }
        let mut ctx = 0;
        if b.avail_u {
            ctx += usize::from(self.mi(b.row - 1, b.col).skip);
        }
        if b.avail_l {
            ctx += usize::from(self.mi(b.row, b.col - 1).skip);
        }
        b.skip = self.read(cdf::SKIP, ctx) == 1;
    }

    /// `read_cdef( )`.
    pub(crate) fn read_cdef(&mut self, b: &Block) {
        let hdr = self.f.hdr;
        if b.skip || hdr.coded_lossless || !self.f.seq.enable_cdef || hdr.allow_intrabc {
            return;
        }
        let (row, col) = (b.row / 16, b.col / 16);
        if self.to.cdef_idx.get(col, row) != -1 {
            return;
        }
        let value = self.sym.literal(u32::from(hdr.cdef.cdef_bits)) as i8;
        self.to
            .cdef_idx
            .each(col, row, b.w4.div_ceil(16), b.h4.div_ceil(16), |v| {
                *v = value
            });
    }

    /// A delta's magnitude: `delta_q_abs` or `delta_lf_abs`, read with `cdf`, and its sign.
    fn read_delta(&mut self, table: cdf::Table, index: usize) -> i32 {
        let mut abs = self.read(table, index) as i32;
        if abs as usize == DELTA_SMALL {
            let bits = self.sym.literal(3) + 1;
            abs = self.sym.literal(bits) as i32 + (1 << bits) + 1;
        }
        if abs != 0 && self.sym.literal(1) == 1 {
            abs = -abs;
        }
        abs
    }

    /// `read_delta_qindex( )`.
    pub(crate) fn read_delta_qindex(&mut self, b: &Block) {
        if (b.size == self.f.sb_size && b.skip) || !self.read_deltas {
            return;
        }
        let reduced = self.read_delta(cdf::DELTA_Q, 0);
        if reduced != 0 {
            self.to.tools.hit(Tool::DeltaQ);
            let delta = reduced << self.f.hdr.delta_q_res;
            self.current_q = (self.current_q + delta).clamp(1, 255);
        }
    }

    /// `read_delta_lf( )`.
    pub(crate) fn read_delta_lf(&mut self, b: &Block) {
        let hdr = self.f.hdr;
        if (b.size == self.f.sb_size && b.skip) || !self.read_deltas || !hdr.delta_lf_present {
            return;
        }
        let count = match (hdr.delta_lf_multi, self.f.num_planes > 1) {
            (false, _) => 1,
            (true, true) => FRAME_LF_COUNT,
            (true, false) => FRAME_LF_COUNT - 2,
        };
        for i in 0..count {
            let reduced = if hdr.delta_lf_multi {
                self.read_delta(cdf::DELTA_LF_MULTI, i)
            } else {
                self.read_delta(cdf::DELTA_LF, 0)
            };
            if reduced == 0 {
                continue;
            }
            self.to.tools.hit(Tool::DeltaLf);
            if let Some(level) = self.delta_lf.get_mut(i) {
                let value = i32::from(*level) + (reduced << hdr.delta_lf_res);
                *level = value.clamp(-MAX_LOOP_FILTER, MAX_LOOP_FILTER) as i8;
            }
        }
    }
}
