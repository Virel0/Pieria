//! `decode_block` (5.11.5): one block's mode info, palette indices, transform sizes,
//! prediction and residual, and what it leaves for the blocks after it.

use crate::consts::{bh4, bw4, mode, refs};
use crate::ec::Symbols;
use crate::frame::{FrameCtx, Mv};
use crate::inter::Shear;
use crate::mvpred::{MvStack, WarpSamples};
use crate::tile::Tile;
use crate::tools::Tool;

mod inter_info;
mod intra_info;
mod mv;
mod palette;
mod ref_frames;
mod segment;
mod tx_size;

pub(crate) use inter_info::{LOCALWARP, OBMC, compound};
pub(crate) use palette::MAP_STRIDE;

/// The block being decoded: the specification's variables of `decode_block` and the syntax
/// under it.
#[derive(Debug, Clone)]
pub(crate) struct Block {
    /// `MiRow`, `MiCol` and `MiSize`.
    pub(crate) row: usize,
    pub(crate) col: usize,
    pub(crate) size: usize,
    /// Its width and height in 4x4 blocks.
    pub(crate) w4: usize,
    pub(crate) h4: usize,
    /// `HasChroma`, `AvailU`, `AvailL`, `AvailUChroma` and `AvailLChroma`.
    pub(crate) has_chroma: bool,
    pub(crate) avail_u: bool,
    pub(crate) avail_l: bool,
    pub(crate) avail_u_chroma: bool,
    pub(crate) avail_l_chroma: bool,
    pub(crate) skip: bool,
    pub(crate) skip_mode: bool,
    pub(crate) segment_id: usize,
    /// `Lossless`.
    pub(crate) lossless: bool,
    pub(crate) is_inter: bool,
    pub(crate) use_intrabc: bool,
    /// `LeftRefFrame` and `AboveRefFrame`.
    pub(crate) left_ref: [i8; 2],
    pub(crate) above_ref: [i8; 2],
    /// What `find_mv_stack` left, and `RefMvIdx`.
    pub(crate) stack: MvStack,
    pub(crate) ref_mv_idx: usize,
    /// `motion_mode`, the samples a local warp is fitted to, and the warp once it is.
    pub(crate) motion_mode: u8,
    pub(crate) warp: WarpSamples,
    pub(crate) warp_done: bool,
    pub(crate) local_warp: Option<([i32; 6], Shear)>,
    /// `interintra` and what comes with it.
    pub(crate) interintra: bool,
    pub(crate) interintra_mode: usize,
    pub(crate) wedge_interintra: bool,
    pub(crate) wedge_index: usize,
    pub(crate) wedge_sign: bool,
    /// `compound_type`, `comp_group_idx`, `compound_idx` and `mask_type`.
    pub(crate) compound_type: u8,
    pub(crate) comp_group_idx: u8,
    pub(crate) compound_idx: u8,
    pub(crate) mask_type: bool,
    /// `YMode`, `UVMode` and their angle deltas.
    pub(crate) y_mode: usize,
    pub(crate) uv_mode: usize,
    pub(crate) angle_delta_y: i32,
    pub(crate) angle_delta_uv: i32,
    pub(crate) use_filter_intra: bool,
    pub(crate) filter_intra_mode: usize,
    /// `CflAlphaU` and `CflAlphaV`.
    pub(crate) cfl_alpha: [i32; 2],
    /// `PaletteSizeY` and `PaletteSizeUV`, and the colours of Y, U and V.
    pub(crate) palette_size: [usize; 2],
    pub(crate) palette: [[u16; 8]; 3],
    /// `TxSize`.
    pub(crate) tx_size: usize,
    /// `RefFrame` and `Mv`.
    pub(crate) ref_frame: [i8; 2],
    pub(crate) mv: [Mv; 2],
    /// `interp_filter`.
    pub(crate) interp_filter: [u8; 2],
    /// `MaxLumaW` and `MaxLumaH`: how far the block's luma is decoded, for chroma from luma.
    pub(crate) max_luma_w: usize,
    pub(crate) max_luma_h: usize,
    /// `PlaneTxType`, of the transform block being decoded.
    pub(crate) plane_tx_type: usize,
}

impl Block {
    /// The block of `size` at (`row`, `col`), with what follows from its place (the start of
    /// `decode_block`).
    pub(crate) fn new<S: Symbols>(t: &Tile<'_, S>, row: usize, col: usize, size: usize) -> Self {
        let mut b = Self::plain(&t.f, row, col, size);
        let (w4, h4) = (b.w4, b.h4);
        let (sx, sy) = (t.f.sub_x == 1, t.f.sub_y == 1);
        let (r, c) = (row as i64, col as i64);
        (b.avail_u, b.avail_l) = (t.is_inside(r - 1, c), t.is_inside(r, c - 1));
        if b.has_chroma {
            b.avail_u_chroma = if sy && h4 == 1 {
                t.is_inside(r - 2, c)
            } else {
                b.avail_u
            };
            b.avail_l_chroma = if sx && w4 == 1 {
                t.is_inside(r, c - 2)
            } else {
                b.avail_l
            };
        }
        b
    }

    /// The block of `size` at (`row`, `col`) of a frame, with nothing around it yet.
    pub(crate) fn plain(f: &FrameCtx<'_>, row: usize, col: usize, size: usize) -> Self {
        let (w4, h4) = (bw4(size), bh4(size));
        let (sx, sy) = (f.sub_x == 1, f.sub_y == 1);
        let has_chroma = if (h4 == 1 && sy && row & 1 == 0) || (w4 == 1 && sx && col & 1 == 0) {
            false
        } else {
            f.num_planes > 1
        };
        Self {
            row,
            col,
            size,
            w4,
            h4,
            has_chroma,
            avail_u: false,
            avail_l: false,
            avail_u_chroma: false,
            avail_l_chroma: false,
            skip: false,
            skip_mode: false,
            segment_id: 0,
            lossless: false,
            is_inter: false,
            use_intrabc: false,
            left_ref: [refs::INTRA, refs::NONE],
            above_ref: [refs::INTRA, refs::NONE],
            stack: MvStack::default(),
            ref_mv_idx: 0,
            motion_mode: 0,
            warp: WarpSamples::default(),
            warp_done: false,
            local_warp: None,
            interintra: false,
            interintra_mode: 0,
            wedge_interintra: false,
            wedge_index: 0,
            wedge_sign: false,
            compound_type: compound::AVERAGE,
            comp_group_idx: 0,
            compound_idx: 1,
            mask_type: false,
            y_mode: mode::DC,
            uv_mode: mode::DC,
            angle_delta_y: 0,
            angle_delta_uv: 0,
            use_filter_intra: false,
            filter_intra_mode: 0,
            cfl_alpha: [0; 2],
            palette_size: [0; 2],
            palette: [[0; 8]; 3],
            tx_size: 0,
            ref_frame: [refs::INTRA, refs::NONE],
            mv: [[0; 2]; 2],
            interp_filter: [0; 2],
            max_luma_w: 0,
            max_luma_h: 0,
            plane_tx_type: 0,
        }
    }
}

impl<S: Symbols> Tile<'_, S> {
    /// `decode_block( r, c, subSize )`, after its first assignments ([`Block::new`]).
    pub(crate) fn decode_block(&mut self, b: &mut Block) {
        let tools = &mut *self.to.tools;
        tools.hit_if(b.w4 == 1 || b.h4 == 1, Tool::Block4);
        tools.hit_if(b.w4 == 32 || b.h4 == 32, Tool::Block128);
        tools.hit_if(!b.has_chroma && self.f.num_planes > 1, Tool::NoChroma);
        self.mode_info(b);
        self.palette_tokens(b);
        self.read_block_tx_size(b);
        if b.skip {
            self.to.tools.hit(Tool::Skip);
            self.reset_block_context(b);
        }
        let (row, col, w4, h4) = (b.row, b.col, b.w4, b.h4);
        let (y_mode, ref_frame, mv, filter) = (b.y_mode as u8, b.ref_frame, b.mv, b.interp_filter);
        let is_inter = b.is_inter;
        let uv_mode = b.uv_mode as u8;
        let (intrabc, comp_idx) = (b.use_intrabc, (b.comp_group_idx, b.compound_idx));
        self.to.mi.each(col, row, w4, h4, |m| {
            m.y_mode = y_mode;
            m.uv_mode = uv_mode;
            m.ref_frame = ref_frame;
            m.written = true;
            if is_inter {
                if !intrabc {
                    (m.comp_group_idx, m.compound_idx) = comp_idx;
                }
                m.interp_filter = filter;
                m.mv = mv;
            }
        });
        self.compute_prediction(b);
        self.residual(b);
        let (skip, skip_mode, size) = (b.skip, b.skip_mode, b.size as u8);
        let segment_id = b.segment_id as u8;
        let palette_size = [b.palette_size[0] as u8, b.palette_size[1] as u8];
        let delta_lf = self.delta_lf;
        self.to.mi.each(col, row, w4, h4, |m| {
            m.is_inter = is_inter;
            m.skip_mode = skip_mode;
            m.skip = skip;
            m.size = size;
            m.segment_id = segment_id;
            m.palette_size = palette_size;
            m.delta_lf = delta_lf;
        });
        self.keep_palette(b);
    }

    /// `reset_block_context( bw4, bh4 )`.
    fn reset_block_context(&mut self, b: &Block) {
        for plane in 0..1 + 2 * usize::from(b.has_chroma) {
            let (sx, sy) = self.f.sub(plane);
            let cols = b.col >> sx..(b.col + b.w4) >> sx;
            let rows = b.row >> sy..(b.row + b.h4) >> sy;
            let c = &mut self.ctx;
            let lines = [
                (c.above_level.get_mut(plane), cols.clone()),
                (c.above_dc.get_mut(plane), cols),
                (c.left_level.get_mut(plane), rows.clone()),
                (c.left_dc.get_mut(plane), rows),
            ];
            for (line, range) in lines {
                if let Some(part) = line.and_then(|l| l.get_mut(range)) {
                    part.fill(0);
                }
            }
        }
    }

    /// `mode_info( )`.
    fn mode_info(&mut self, b: &mut Block) {
        if self.f.hdr.is_intra() {
            self.intra_frame_mode_info(b);
        } else {
            self.inter_frame_mode_info(b);
        }
    }
}
