//! Reading a tile's symbols (6.4): its superblocks, their partitions and each block's modes
//! and coefficients, kept in the frame's grid and on the tile column's tape for the frame to
//! be reconstructed from.

pub(crate) mod modes;
mod mvs;
mod refs;
pub(crate) mod tokens;

use pieria_core::{Error, Limits};
use pieria_headers::vp9::{FrameHeader, filter_levels};

use crate::boolean::{Bits, What};
use crate::compressed::Modes;
use crate::grid::{Column, Mi, Motion, Mv, SubMvs};
use crate::probs::{Counts, Probs};
use crate::tables::probs::KF_PARTITION_PROBS;
use crate::tables::sizes as t;
use crate::tape::Tape;
use crate::trees;
use crate::util::{at, bump, idx, put, row};

/// `BLOCK_8X8` and `BLOCK_64X64`.
pub(crate) const BLOCK_8X8: usize = 3;
pub(crate) const BLOCK_64X64: usize = 12;
/// `BLOCK_INVALID`.
const BLOCK_INVALID: usize = 14;
/// The partition types.
const PARTITION_NONE: u8 = 0;
const PARTITION_HORZ: u8 = 1;
const PARTITION_VERT: u8 = 2;
const PARTITION_SPLIT: u8 = 3;

/// What a frame's tiles are read under: its headers and what follows from them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameCtx<'a> {
    pub(crate) hdr: &'a FrameHeader,
    /// What the compressed header says.
    pub(crate) modes: Modes,
    /// The probabilities, as the compressed header left them.
    pub(crate) probs: &'a Probs,
    /// `MiRows` and `MiCols`.
    pub(crate) mi_rows: usize,
    pub(crate) mi_cols: usize,
    /// `subsampling_x` and `subsampling_y`, as shifts.
    pub(crate) sub_x: usize,
    pub(crate) sub_y: usize,
    /// `BitDepth`.
    pub(crate) bit_depth: u32,
    /// `Lossless`.
    pub(crate) lossless: bool,
    /// The frame before, where `UsePrevFrameMvs` is 1: `PrevMvs` and `PrevRefFrames`.
    pub(crate) prev: Option<&'a Motion>,
    /// `PrevSegmentIds`, a row of `MiCols` after another; all 0 where it is empty.
    pub(crate) prev_segments: &'a [u8],
    /// `LvlLookup` (8.8.1).
    pub(crate) levels: [[[u8; 2]; 4]; 8],
    /// Whether the probabilities adapt after the frame (6.1.2), so that its coefficients'
    /// symbols need counting; the others' are counted always, there being few.
    pub(crate) counting: bool,
}

impl<'a> FrameCtx<'a> {
    /// What the tiles of the frame `hdr` of `size` (`MiRows`, `MiCols`) are read under, with
    /// `modes` and `probs` as its compressed header left them; `prev` is the motion vectors of
    /// the frame before, if `UsePrevFrameMvs` is 1, and `PrevSegmentIds`.
    pub(crate) fn new(
        hdr: &'a FrameHeader,
        (modes, probs): (Modes, &'a Probs),
        [mi_rows, mi_cols]: [usize; 2],
        prev: (Option<&'a Motion>, &'a [u8]),
    ) -> Self {
        Self {
            hdr,
            modes,
            probs,
            mi_rows,
            mi_cols,
            sub_x: 1,
            sub_y: 1,
            bit_depth: u32::from(hdr.color.bit_depth),
            lossless: hdr.quantization.lossless(),
            prev: prev.0.filter(|p| p.size == [mi_rows, mi_cols]),
            prev_segments: prev.1,
            levels: std::array::from_fn(|segment| filter_levels(hdr, segment)),
            counting: !hdr.error_resilient_mode && !hdr.frame_parallel_decoding_mode,
        }
    }
    /// `seg_feature_active( feature )` for a block of `segment`.
    #[inline]
    pub(crate) fn seg_active(&self, segment: u8, feature: usize) -> bool {
        let s = &self.hdr.segmentation;
        s.enabled && at(row(&s.feature_enabled, usize::from(segment)), feature)
    }

    /// `FeatureData[ segment ][ feature ]`.
    #[inline]
    pub(crate) fn seg_data(&self, segment: u8, feature: usize) -> i16 {
        at(
            row(&self.hdr.segmentation.feature_data, usize::from(segment)),
            feature,
        )
    }
}

/// The contexts kept along the top of a tile column (7.4.1): `AboveNonzeroContext` of each
/// plane, `AbovePartitionContext` and `AboveSegPredContext`, from the column's first block.
#[derive(Debug, Clone, Default)]
pub(crate) struct Above {
    pub(crate) nonzero: [Vec<u8>; 3],
    pub(crate) partition: Vec<u8>,
    pub(crate) seg_pred: Vec<u8>,
}

impl Above {
    /// The contexts of a tile column `cols` blocks wide, all 0, for chroma subsampled across
    /// by `sub_x`.
    pub(crate) fn new(cols: usize, sub_x: usize) -> Self {
        let cols = cols.next_multiple_of(8);
        Self {
            nonzero: [
                vec![0; cols * 2],
                vec![0; (cols * 2) >> sub_x],
                vec![0; (cols * 2) >> sub_x],
            ],
            partition: vec![0; cols],
            seg_pred: vec![0; cols],
        }
    }
}

/// The contexts kept down the left of a superblock (7.4.2).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Left {
    pub(crate) nonzero: [[u8; 16]; 3],
    pub(crate) partition: [u8; 8],
    pub(crate) seg_pred: [u8; 8],
}

/// The block being read (6.4.4).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Block {
    /// `MiRow`, `MiCol` and `MiSize`.
    pub(crate) row: usize,
    pub(crate) col: usize,
    pub(crate) size: usize,
    /// Its width and height in 8x8 blocks.
    pub(crate) w8: usize,
    pub(crate) h8: usize,
    /// The blocks above and to the left, where `AvailU` and `AvailL` are 1.
    pub(crate) above: Option<Mi>,
    pub(crate) left: Option<Mi>,
    /// What is kept of it, and the motion vectors of its 4x4 blocks, if it is smaller than 8 by 8.
    pub(crate) mi: Mi,
    pub(crate) sub_mvs: SubMvs,
    /// `NearestMv`, `NearMv` and `BestMv`.
    pub(crate) nearest: [Mv; 2],
    pub(crate) near: [Mv; 2],
    pub(crate) best: [Mv; 2],
    /// `ModeContext[ ref_frame[ 0 ] ]`.
    pub(crate) mode_context: u8,
    /// `EobTotal`.
    pub(crate) eob_total: u32,
}

/// One tile being read.
pub(crate) struct Tile<'a, D: Bits> {
    pub(crate) f: &'a FrameCtx<'a>,
    pub(crate) d: D,
    /// The blocks of the tile's column.
    pub(crate) cells: &'a mut Column,
    pub(crate) counts: &'a mut Counts,
    pub(crate) tape: &'a mut Tape,
    pub(crate) above: &'a mut Above,
    pub(crate) left: Left,
    pub(crate) b: Block,
    pub(crate) cache: &'a mut tokens::TokenCache,
}

impl<D: Bits> Tile<'_, D> {
    /// `decode_tile( )` (6.4.2) over the rows of blocks from `rows.0` to before `rows.1`.
    /// Refused where the tape outgrows the limits. Says whether the symbols ran past the
    /// data, where zeros were read (9.2.2).
    pub(crate) fn decode(&mut self, rows: (usize, usize), limits: &Limits) -> Result<bool, Error> {
        for r in (rows.0..rows.1).step_by(8) {
            self.tape.within(limits)?;
            self.row(r);
        }
        Ok(self.d.overrun())
    }

    /// The row of superblocks at row `r` of blocks of `decode_tile( )`.
    pub(crate) fn row(&mut self, r: usize) {
        self.left = Left::default();
        self.tape.start_row();
        for c in (self.cells.start..self.cells.end).step_by(8) {
            self.partition(r, c, BLOCK_64X64);
        }
    }

    /// The context `partition` is read in (9.3.2).
    fn partition_ctx(&self, r: usize, c: usize, bsize: usize, num8x8: usize) -> usize {
        let bsl = idx(&t::MI_WIDTH_LOG2_LOOKUP, bsize);
        let boffset = 3 - bsl;
        let x = c - self.cells.start;
        let above = self.above.partition.iter().skip(x).take(num8x8);
        let left = self.left.partition.iter().skip(r & 7).take(num8x8);
        let above = above.fold(0, |all, &a| all | a) & (1 << boffset) != 0;
        let left = left.fold(0, |all, &l| all | l) & (1 << boffset) != 0;
        bsl * 4 + usize::from(left) * 2 + usize::from(above)
    }

    /// `decode_partition( r, c, bsize )` (6.4.3).
    fn partition(&mut self, r: usize, c: usize, bsize: usize) {
        let f = self.f;
        if r >= f.mi_rows || c >= f.mi_cols {
            return;
        }
        let num8x8 = idx(&t::NUM_8X8_BLOCKS_WIDE_LOOKUP, bsize);
        let half = num8x8 >> 1;
        let has_rows = r + half < f.mi_rows;
        let has_cols = c + half < f.mi_cols;
        let ctx = self.partition_ctx(r, c, bsize, num8x8);
        self.d.about(What::Partition(bsize));
        let probs = if f.hdr.intra() {
            row(&KF_PARTITION_PROBS, ctx)
        } else {
            row(&f.probs.partition, ctx)
        };
        let partition = match (has_rows, has_cols) {
            (true, true) => self.d.tree(&trees::PARTITION, probs),
            (false, true) if self.d.read(probs[1]) => PARTITION_SPLIT,
            (false, true) => PARTITION_HORZ,
            (true, false) if self.d.read(probs[2]) => PARTITION_SPLIT,
            (true, false) => PARTITION_VERT,
            (false, false) => PARTITION_SPLIT,
        };
        if let Some(counts) = self.counts.partition.get_mut(ctx) {
            bump(counts, usize::from(partition));
        }
        let subsize = idx(row(&t::SUBSIZE_LOOKUP, usize::from(partition)), bsize);
        if subsize == BLOCK_INVALID {
            // No conformant stream asks for it: 64x64 blocks stand in, which read on.
            return;
        }
        if subsize < BLOCK_8X8 || partition == PARTITION_NONE {
            self.block(r, c, subsize);
        } else if partition == PARTITION_HORZ {
            self.block(r, c, subsize);
            if has_rows {
                self.block(r + half, c, subsize);
            }
        } else if partition == PARTITION_VERT {
            self.block(r, c, subsize);
            if has_cols {
                self.block(r, c + half, subsize);
            }
        } else {
            self.partition(r, c, subsize);
            self.partition(r, c + half, subsize);
            self.partition(r + half, c, subsize);
            self.partition(r + half, c + half, subsize);
        }
        if bsize == BLOCK_8X8 || partition != PARTITION_SPLIT {
            let above = 15 >> at(&t::B_WIDTH_LOG2_LOOKUP, subsize);
            let left = 15 >> at(&t::B_HEIGHT_LOG2_LOOKUP, subsize);
            let x = c - self.cells.start;
            for a in self.above.partition.iter_mut().skip(x).take(num8x8) {
                *a = above;
            }
            for l in self.left.partition.iter_mut().skip(r & 7).take(num8x8) {
                *l = left;
            }
        }
    }

    /// `decode_block( r, c, subsize )` (6.4.4).
    fn block(&mut self, r: usize, c: usize, subsize: usize) {
        let start = self.cells.start;
        self.b = Block {
            row: r,
            col: c,
            size: subsize,
            w8: idx(&t::NUM_8X8_BLOCKS_WIDE_LOOKUP, subsize),
            h8: idx(&t::NUM_8X8_BLOCKS_HIGH_LOOKUP, subsize),
            above: r.checked_sub(1).and_then(|r| self.cells.get(r, c)).copied(),
            left: (c > start)
                .then(|| self.cells.get(r, c - 1).copied())
                .flatten(),
            ..Block::default()
        };
        self.b.mi.size = subsize as u8;
        self.b.mi.ref_frame = [0, -1];
        self.d.about(What::Other);
        if self.f.hdr.intra() {
            self.intra_frame_mode_info();
        } else {
            self.inter_frame_mode_info();
        }
        let mark = self.tape.counts.len();
        self.d.about(What::Tokens);
        self.residual();
        let b = &mut self.b;
        if b.mi.is_inter() && subsize >= BLOCK_8X8 && b.eob_total == 0 && !b.mi.skip {
            b.mi.skip = true;
            // Every transform block was empty: reconstruction won't look for them.
            self.tape.counts.truncate(mark);
        }
        let levels = row(&self.f.levels, usize::from(b.mi.segment_id));
        let mode_type = usize::from(matches!(b.mi.y_mode, 10 | 11 | 13));
        b.mi.level = at(row(levels, b.mi.ref_frame[0].max(0) as usize), mode_type);
        self.cells.fill([r, c], [b.w8, b.h8], &b.mi, &b.sub_mvs);
    }

    /// Sets `n` entries of a context row from `from`.
    #[inline]
    pub(crate) fn set(context: &mut [u8], from: usize, n: usize, value: u8) {
        for i in from..from + n {
            put(context, i, value);
        }
    }
}
