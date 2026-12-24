//! One tile being read (5.11.2): its symbols, its CDFs, the contexts kept along its top and
//! left, and the walk over its superblocks. What it reads goes to the frame's grids and onto a
//! tape, which the painter makes the tile's samples from.

use pieria_core::{Error, Limits};

use crate::block::Block;
use crate::cdf::{Cdfs, Table};
use crate::ec::Symbols;
use crate::frame::{FrameCtx, Mi};
use crate::plane::Grid;
use crate::residual::Levels;
use crate::restore::LrUnits;
use crate::tape::Tape;
use crate::tools::{Tool, Tools};
use crate::util::at;

mod partition;
mod restoration;

pub(crate) use restoration::LrRefs;

/// The mutable parts of a frame its tiles decode into.
#[derive(Debug)]
pub(crate) struct Target<'a> {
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
        Scratch::fits(cols, rows, limits)?;
        // Blocks reach up to a superblock past the frame's edge.
        let (cols, rows) = (cols + 32, rows + 32);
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

/// What a tile works with besides the frame: its contexts and its block buffers, made once
/// for a frame and handed from tile to tile.
#[derive(Debug)]
pub(crate) struct Scratch {
    ctx: Contexts,
    levels: Levels,
    color_map: [Vec<u8>; 2],
    tx_types: TxTypes,
    tape: Tape,
}

/// `TxTypes` for the 4x4 blocks of a superblock, a row after another.
#[derive(Debug)]
pub(crate) struct TxTypes(Box<[[u8; 32]; 32]>);

impl TxTypes {
    /// The type of the luma transform block over the 4x4 block at (`col`, `row`).
    #[inline]
    pub(crate) fn get(&self, col: usize, row: usize) -> usize {
        usize::from(at(&at(&*self.0, row % 32), col % 32))
    }

    /// Sets the type over the `w` by `h` blocks from (`col`, `row`).
    #[inline]
    pub(crate) fn set(&mut self, [col, row]: [usize; 2], [w, h]: [usize; 2], tx_type: usize) {
        for row in self.0.iter_mut().skip(row % 32).take(h) {
            for v in row.iter_mut().skip(col % 32).take(w) {
                *v = tx_type as u8;
            }
        }
    }
}

impl Scratch {
    /// Whether the scratch space of a frame of `cols` by `rows` 4x4 blocks is within `limits`.
    pub(crate) fn fits(cols: usize, rows: usize, limits: &Limits) -> Result<(), Error> {
        limits.allocation(((cols + rows + 64) * 48) as u64, 0)?;
        Ok(())
    }

    /// Scratch space for the tiles of a frame of `cols` by `rows` 4x4 blocks.
    pub(crate) fn new(cols: usize, rows: usize, limits: &Limits) -> Result<Self, Error> {
        Ok(Self {
            ctx: Contexts::new(cols, rows, limits)?,
            levels: Levels::new(),
            color_map: [vec![0; 64 * 64], vec![0; 64 * 64]],
            tx_types: TxTypes(Box::new([[0; 32]; 32])),
            tape: Tape::default(),
        })
    }

    /// What was read into it last.
    pub(crate) fn into_tape(self) -> Tape {
        self.tape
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
    /// `CurrentQIndex`, `DeltaLF` and `ReadDeltas`.
    pub(crate) current_q: i32,
    pub(crate) delta_lf: [i8; 4],
    /// What the next restoration unit's coefficients are coded against.
    pub(crate) lr_refs: LrRefs,
    pub(crate) read_deltas: bool,
    /// The levels of the transform block being read.
    pub(crate) levels: Levels,
    /// `ColorMapY` and `ColorMapUV`, 64 entries a row.
    pub(crate) color_map: [Vec<u8>; 2],
    /// `TxTypes` of the superblock being read.
    pub(crate) tx_types: TxTypes,
    /// What was read, for the painter.
    pub(crate) tape: Tape,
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
            levels,
            color_map,
            tx_types,
            tape,
        } = scratch;
        Self {
            f,
            sym,
            cdf,
            to,
            at,
            ctx,
            current_q: i32::from(f.hdr.quantization.base_q_idx),
            delta_lf: [0; 4],
            lr_refs: LrRefs::default(),
            read_deltas: false,
            levels,
            color_map,
            tx_types,
            tape,
        }
    }

    /// Ends the tile: its symbols, the CDFs it ended with, and its scratch space for the
    /// next tile.
    pub(crate) fn finish(self) -> (S, Cdfs, Scratch) {
        let scratch = Scratch {
            ctx: self.ctx,
            levels: self.levels,
            color_map: self.color_map,
            tx_types: self.tx_types,
            tape: self.tape,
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

    /// `decode_tile( )`, `read` called with each superblock read, on the tape after those
    /// before it, and its place. Stops early, giving `false`, if the tile's data is damaged.
    pub(crate) fn decode(&mut self, mut read: impl FnMut(&mut Self, usize, usize)) -> bool {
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
                self.read_lr(row, col);
                self.decode_partition(row, col, self.f.sb_size);
                if self.sym.failed() {
                    return false;
                }
                read(self, row, col);
            }
        }
        true
    }

    /// `clear_cdef( r, c )`.
    fn clear_cdef(&mut self, row: usize, col: usize) {
        let n = self.f.sb4 / 16;
        self.to.cdef_idx.each(col / 16, row / 16, n, n, |v| *v = -1);
    }

    /// The block at (`row`, `col`) of the frame, in 4x4 blocks.
    #[inline]
    pub(crate) fn mi(&self, row: usize, col: usize) -> Mi {
        self.to.mi.get(col, row)
    }

    /// `InterTxSizes[ row ][ col ]`.
    #[inline]
    pub(crate) fn inter_tx_size(&self, row: usize, col: usize) -> usize {
        usize::from(self.to.mi.cell(col, row).inter_tx_size)
    }

    /// Runs one block: `decode_block( r, c, subSize )`.
    fn block(&mut self, row: usize, col: usize, size: usize) {
        let mut b = Block::new(self, row, col, size);
        self.decode_block(&mut b);
    }
}
