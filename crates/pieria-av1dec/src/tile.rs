//! One tile being decoded (5.11.2): its symbols, its CDFs, the contexts kept along its top
//! and left, and the walk over its superblocks.

use pieria_core::{Error, Limits};

use crate::block::Block;
use crate::cdf::{Cdfs, Table};
use crate::ec::Symbols;
use crate::frame::{FrameCtx, Mi};
use crate::inter::{self, MAX_SIDE, WedgeMasks};
use crate::picture::Picture;
use crate::plane::Grid;
use crate::residual::Levels;
use crate::restore::LrUnits;
use crate::tools::{Tool, Tools};
use crate::transform::Coefs;
use crate::util::put;

mod partition;
mod restoration;

pub(crate) use restoration::LrRefs;

/// The mutable parts of a frame its tiles decode into.
#[derive(Debug)]
pub(crate) struct Target<'a> {
    pub(crate) picture: &'a mut Picture,
    pub(crate) mi: &'a mut Grid<Mi>,
    /// `cdef_idx` of each 64x64 block, -1 where none was read.
    pub(crate) cdef_idx: &'a mut Grid<i8>,
    /// What each loop restoration unit read.
    pub(crate) lr: &'a mut LrUnits,
    pub(crate) tools: &'a mut Tools,
}

/// Where a tile lies, in 4x4 blocks: `MiRowStart`, `MiRowEnd`, `MiColStart`, `MiColEnd`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bounds {
    pub(crate) row_start: usize,
    pub(crate) row_end: usize,
    pub(crate) col_start: usize,
    pub(crate) col_end: usize,
}

/// The contexts a tile keeps of the blocks above (by column) and left (by row) of the one
/// being decoded, each indexed by the place in the frame, in a plane's 4x4 blocks.
#[derive(Debug, Default)]
pub(crate) struct Contexts {
    /// `AboveLevelContext` and `AboveDcContext`, of each plane.
    pub(crate) above_level: [Vec<u8>; 3],
    pub(crate) above_dc: [Vec<u8>; 3],
    /// `LeftLevelContext` and `LeftDcContext`.
    pub(crate) left_level: [Vec<u8>; 3],
    pub(crate) left_dc: [Vec<u8>; 3],
    /// `AboveSegPredContext` and `LeftSegPredContext`.
    pub(crate) above_seg_pred: Vec<u8>,
    pub(crate) left_seg_pred: Vec<u8>,
    /// `PaletteColors` of the blocks above and left, for luma and for chroma (U).
    pub(crate) above_palette: [Vec<[u16; 8]>; 2],
    pub(crate) left_palette: [Vec<[u16; 8]>; 2],
}

impl Contexts {
    /// Contexts for a frame of `cols` by `rows` 4x4 blocks.
    fn new(cols: usize, rows: usize, limits: &Limits) -> Result<Self, Error> {
        // Blocks reach up to a superblock past the frame's edge.
        let (cols, rows) = (cols + 32, rows + 32);
        limits.allocation(((cols + rows) * 48) as u64, 0)?;
        let line = |n: usize| [vec![0u8; n], vec![0u8; n], vec![0u8; n]];
        Ok(Self {
            above_level: line(cols),
            above_dc: line(cols),
            left_level: line(rows),
            left_dc: line(rows),
            above_seg_pred: vec![0; cols],
            left_seg_pred: vec![0; rows],
            above_palette: [vec![[0; 8]; cols], vec![[0; 8]; cols]],
            left_palette: [vec![[0; 8]; rows], vec![[0; 8]; rows]],
        })
    }

    /// `clear_above_context( )`.
    fn clear_above(&mut self) {
        for plane in self.above_level.iter_mut().chain(&mut self.above_dc) {
            plane.fill(0);
        }
        self.above_seg_pred.fill(0);
    }

    /// `clear_left_context( )`.
    fn clear_left(&mut self) {
        for plane in self.left_level.iter_mut().chain(&mut self.left_dc) {
            plane.fill(0);
        }
        self.left_seg_pred.fill(0);
    }
}

/// `BlockDecoded`: which 4x4 blocks of the superblock being decoded, and of the row above and
/// the column left of it, are decoded, for each plane.
#[derive(Debug, Clone)]
pub(crate) struct Decoded {
    flags: Vec<bool>,
}

/// The superblock's 32 blocks each way, and one before and one after.
const DECODED_SIDE: usize = 34;

impl Decoded {
    fn new() -> Self {
        Self {
            flags: vec![false; 3 * DECODED_SIDE * DECODED_SIDE],
        }
    }

    fn place(plane: usize, y: i32, x: i32) -> usize {
        let (y, x) = ((y + 1).max(0) as usize, (x + 1).max(0) as usize);
        (plane * DECODED_SIDE + y.min(DECODED_SIDE - 1)) * DECODED_SIDE + x.min(DECODED_SIDE - 1)
    }

    /// `BlockDecoded[ plane ][ y ][ x ]`.
    pub(crate) fn get(&self, plane: usize, y: i32, x: i32) -> bool {
        self.flags
            .get(Self::place(plane, y, x))
            .copied()
            .unwrap_or(false)
    }

    /// Sets `BlockDecoded[ plane ][ y ][ x ]`.
    pub(crate) fn set(&mut self, plane: usize, y: i32, x: i32, value: bool) {
        put(&mut self.flags, Self::place(plane, y, x), value);
    }
}

/// What a tile works with besides the frame: its contexts and its block buffers, made once
/// for a frame and handed from tile to tile.
#[derive(Debug)]
pub(crate) struct Scratch {
    ctx: Contexts,
    decoded: Decoded,
    levels: Levels,
    coefs: Coefs,
    mids: Vec<i16>,
    luma: Vec<i32>,
    color_map: [Vec<u8>; 2],
    pred: Vec<u16>,
    preds: [Vec<i16>; 2],
    work: inter::Work,
    mask: Vec<u8>,
    wedges: WedgeMasks,
}

impl Scratch {
    /// Scratch space for the tiles of a frame of `cols` by `rows` 4x4 blocks.
    pub(crate) fn new(cols: usize, rows: usize, limits: &Limits) -> Result<Self, Error> {
        Ok(Self {
            ctx: Contexts::new(cols, rows, limits)?,
            decoded: Decoded::new(),
            levels: Levels::new(),
            coefs: Coefs::new(),
            mids: vec![0; 64 * 32],
            luma: vec![0; 32 * 32],
            color_map: [vec![0; 64 * 64], vec![0; 64 * 64]],
            pred: vec![0; 64 * 64],
            preds: [vec![0; MAX_SIDE * MAX_SIDE], vec![0; MAX_SIDE * MAX_SIDE]],
            work: inter::Work::default(),
            mask: vec![0; MAX_SIDE * MAX_SIDE],
            wedges: WedgeMasks::new(),
        })
    }
}

/// A tile being decoded.
pub(crate) struct Tile<'a, S: Symbols> {
    pub(crate) f: FrameCtx<'a>,
    pub(crate) sym: S,
    pub(crate) cdf: Cdfs,
    pub(crate) to: Target<'a>,
    pub(crate) at: Bounds,
    pub(crate) ctx: Contexts,
    pub(crate) decoded: Decoded,
    /// `CurrentQIndex`, `DeltaLF` and `ReadDeltas`.
    pub(crate) current_q: i32,
    pub(crate) delta_lf: [i8; 4],
    /// What the next restoration unit's coefficients are coded against.
    pub(crate) lr_refs: LrRefs,
    pub(crate) read_deltas: bool,
    /// The levels of the transform block being read, its coefficients dequantized, and the
    /// values between the two passes of its inverse transform.
    pub(crate) levels: Levels,
    pub(crate) coefs: Coefs,
    pub(crate) mids: Vec<i16>,
    /// The luma samples chroma is predicted from, a chroma block's worth.
    pub(crate) luma: Vec<i32>,
    /// `ColorMapY` and `ColorMapUV`, 64 entries a row.
    pub(crate) color_map: [Vec<u8>; 2],
    /// A predicted block's samples.
    pub(crate) pred: Vec<u16>,
    /// `preds`: an inter block's prediction from each of its reference frames, less what
    /// [`inter::BIAS`] says for a compound's, and what the predictions are worked out in.
    pub(crate) preds: [Vec<i16>; 2],
    pub(crate) work: inter::Work,
    /// `Mask`, [`MAX_SIDE`] entries a row, and the wedge masks it may be taken from.
    pub(crate) mask: Vec<u8>,
    pub(crate) wedges: WedgeMasks,
}

impl<'a, S: Symbols> Tile<'a, S> {
    /// A tile of the frame `f` describes, reading `sym` with `cdf` to start from.
    pub(crate) fn new(
        f: FrameCtx<'a>,
        sym: S,
        cdf: Cdfs,
        to: Target<'a>,
        at: Bounds,
        scratch: Scratch,
    ) -> Self {
        let Scratch {
            ctx,
            decoded,
            levels,
            coefs,
            mids,
            luma,
            color_map,
            pred,
            preds,
            work,
            mask,
            wedges,
        } = scratch;
        Self {
            f,
            sym,
            cdf,
            to,
            at,
            ctx,
            decoded,
            current_q: i32::from(f.hdr.quantization.base_q_idx),
            delta_lf: [0; 4],
            lr_refs: LrRefs::default(),
            read_deltas: false,
            levels,
            coefs,
            mids,
            luma,
            color_map,
            pred,
            preds,
            work,
            mask,
            wedges,
        }
    }

    /// Ends the tile: its symbols, the CDFs it ended with, and its scratch space for the
    /// next tile.
    pub(crate) fn finish(self) -> (S, Cdfs, Scratch) {
        let scratch = Scratch {
            ctx: self.ctx,
            decoded: self.decoded,
            levels: self.levels,
            coefs: self.coefs,
            mids: self.mids,
            luma: self.luma,
            color_map: self.color_map,
            pred: self.pred,
            preds: self.preds,
            work: self.work,
            mask: self.mask,
            wedges: self.wedges,
        };
        (self.sym, self.cdf, scratch)
    }

    /// Reads a symbol with CDF `index` of `table`.
    #[inline]
    pub(crate) fn read(&mut self, table: Table, index: usize) -> usize {
        self.sym.symbol(self.cdf.get(table, index))
    }

    /// `is_inside( row, col )`: whether a block lies in this tile.
    #[inline]
    pub(crate) fn is_inside(&self, row: i64, col: i64) -> bool {
        col >= self.at.col_start as i64
            && col < self.at.col_end as i64
            && row >= self.at.row_start as i64
            && row < self.at.row_end as i64
    }

    /// `decode_tile( )`. Stops early, giving `false`, if the tile's data is damaged.
    pub(crate) fn decode(&mut self) -> bool {
        self.ctx.clear_above();
        self.delta_lf = [0; 4];
        self.lr_refs = LrRefs::default();
        let sb4 = self.f.sb4;
        self.to
            .tools
            .hit(if sb4 == 32 { Tool::Sb128 } else { Tool::Sb64 });
        for row in (self.at.row_start..self.at.row_end).step_by(sb4) {
            self.ctx.clear_left();
            for col in (self.at.col_start..self.at.col_end).step_by(sb4) {
                self.read_deltas = self.f.hdr.delta_q_present;
                self.clear_cdef(row, col);
                self.clear_block_decoded(row, col);
                self.read_lr(row, col);
                self.decode_partition(row, col, self.f.sb_size);
                if self.sym.failed() {
                    return false;
                }
            }
        }
        true
    }

    /// `clear_cdef( r, c )`.
    fn clear_cdef(&mut self, row: usize, col: usize) {
        let n = self.f.sb4 / 16;
        self.to.cdef_idx.each(col / 16, row / 16, n, n, |v| *v = -1);
    }

    /// `clear_block_decoded_flags( r, c, sbSize4 )`.
    fn clear_block_decoded(&mut self, row: usize, col: usize) {
        let sb4 = self.f.sb4 as i32;
        for plane in 0..self.f.num_planes {
            let (sx, sy) = self.f.sub(plane);
            let width4 = (self.at.col_end.saturating_sub(col) >> sx) as i32;
            let height4 = (self.at.row_end.saturating_sub(row) >> sy) as i32;
            for y in -1..=(sb4 >> sy) {
                for x in -1..=(sb4 >> sx) {
                    let value = (y < 0 && x < width4) || (x < 0 && y < height4);
                    self.decoded.set(plane, y, x, value);
                }
            }
            self.decoded.set(plane, sb4 >> sy, -1, false);
        }
    }

    /// The block at (`row`, `col`) of the frame, in 4x4 blocks.
    #[inline]
    pub(crate) fn mi(&self, row: usize, col: usize) -> Mi {
        self.to.mi.get(col, row)
    }

    /// Runs one block: `decode_block( r, c, subSize )`.
    fn block(&mut self, row: usize, col: usize, size: usize) {
        let mut b = Block::new(self, row, col, size);
        self.decode_block(&mut b);
    }
}
