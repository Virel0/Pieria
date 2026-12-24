//! `decode_block` (5.11.5): one block's mode info, palette indices, transform sizes,
//! prediction and residual, and what it leaves for the blocks after it.

use crate::consts::{bh4, bw4, mode, refs};
use crate::ec::Symbols;
use crate::frame::Mv;
use crate::tile::Tile;
use crate::tools::Tool;

mod intra_info;
mod palette;
mod segment;
mod tx_size;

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
        let (w4, h4) = (bw4(size), bh4(size));
        let (sx, sy) = (t.f.sub_x == 1, t.f.sub_y == 1);
        let has_chroma = if (h4 == 1 && sy && row & 1 == 0) || (w4 == 1 && sx && col & 1 == 0) {
            false
        } else {
            t.f.num_planes > 1
        };
        let (r, c) = (row as i64, col as i64);
        let avail_u = t.is_inside(r - 1, c);
        let avail_l = t.is_inside(r, c - 1);
        let (mut avail_u_chroma, mut avail_l_chroma) = (avail_u, avail_l);
        if has_chroma {
            if sy && h4 == 1 {
                avail_u_chroma = t.is_inside(r - 2, c);
            }
            if sx && w4 == 1 {
                avail_l_chroma = t.is_inside(r, c - 2);
            }
        } else {
            (avail_u_chroma, avail_l_chroma) = (false, false);
        }
        Self {
            row,
            col,
            size,
            w4,
            h4,
            has_chroma,
            avail_u,
            avail_l,
            avail_u_chroma,
            avail_l_chroma,
            skip: false,
            skip_mode: false,
            segment_id: 0,
            lossless: false,
            is_inter: false,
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
        self.to.mi.each(col, row, w4, h4, |m| {
            m.y_mode = y_mode;
            m.uv_mode = uv_mode;
            m.ref_frame = ref_frame;
            if is_inter {
                m.interp_filter = filter;
                m.mv = mv;
            }
        });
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
        self.intra_frame_mode_info(b);
    }
}
