//! `decode_block` (5.11.5): one block's mode info, palette indices, transform sizes and
//! residual read, and what it leaves for the blocks after it and for the painter.

use crate::consts::{bh4, bw4, mode, refs, tx};
use crate::ec::Symbols;
use crate::frame::{FrameCtx, Mi, Mv};
use crate::inter::Warp;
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
    /// `qindex`: what its coefficients are dequantized with (`get_qidx( 0, segment_id )`).
    pub(crate) q_index: u8,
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
    /// `motion_mode`, and the samples a local warp is fitted to.
    pub(crate) motion_mode: u8,
    pub(crate) warp: WarpSamples,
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
    /// Whether its luma transform blocks have sizes of their own (`InterTxSizes`), which the
    /// frame's array holds.
    pub(crate) tx_split: bool,
    /// `RefFrame` and `Mv`.
    pub(crate) ref_frame: [i8; 2],
    pub(crate) mv: [Mv; 2],
    /// `interp_filter`.
    pub(crate) interp_filter: [u8; 2],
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
            q_index: 0,
            lossless: false,
            is_inter: false,
            use_intrabc: false,
            left_ref: [refs::INTRA, refs::NONE],
            above_ref: [refs::INTRA, refs::NONE],
            stack: MvStack::default(),
            ref_mv_idx: 0,
            motion_mode: 0,
            warp: WarpSamples::default(),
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
            tx_split: false,
            ref_frame: [refs::INTRA, refs::NONE],
            mv: [[0; 2]; 2],
            interp_filter: [0; 2],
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
        // 0 to 255, as `current_q` is and `qindex` holds what a segment adds to it.
        b.q_index = self.f.qindex(false, b.segment_id, self.current_q) as u8;
        self.residual(b);
        self.keep(b);
        self.keep_palette(b);
        let warp = if b.is_inter && b.motion_mode == LOCALWARP {
            Warp::fitted(b)
        } else {
            None
        };
        self.tape.block(b, warp);
    }

    /// Keeps what the frame's arrays hold for each 4x4 block of `b`.
    fn keep(&mut self, b: &Block) {
        let luma = b.tx_size as u8;
        let chroma = if b.lossless {
            tx::T4X4
        } else {
            self.plane_tx_size(b, 1, b.tx_size)
        } as u8;
        let mut mi = Mi {
            size: b.size as u8,
            y_mode: b.y_mode as u8,
            uv_mode: b.uv_mode as u8,
            ref_frame: b.ref_frame,
            is_inter: b.is_inter,
            skip_mode: b.skip_mode,
            skip: b.skip,
            inter_tx_size: luma,
            segment_id: b.segment_id as u8,
            palette_size: b.palette_size.map(|n| n as u8),
            levels: self
                .f
                .filter_levels(self.delta_lf, b.segment_id, b.ref_frame[0], b.y_mode),
            written: true,
            lf_tx: [luma, chroma, chroma],
            ..Mi::default()
        };
        if b.is_inter {
            if !b.use_intrabc {
                (mi.comp_group_idx, mi.compound_idx) = (b.comp_group_idx, b.compound_idx);
            }
            (mi.interp_filter, mi.mv) = (b.interp_filter, b.mv);
        }
        let grid = &mut self.to.mi;
        grid.place([b.col, b.row], [b.w4, b.h4], mi, b.tx_split);
        if b.has_chroma && (b.w4 == 1 || b.h4 == 1) {
            // The chroma block covers luma blocks before this one, of which the first holds
            // its transform size.
            let (sx, sy) = self.f.sub(1);
            let at = [b.col >> sx, b.row >> sy];
            let size = [
                ((b.col + b.w4) >> sx) - at[0],
                ((b.row + b.h4) >> sy) - at[1],
            ];
            let first = [at[0] << sx, at[1] << sy];
            grid.set_chroma_tx(first, size, [sx, sy], chroma);
        }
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
