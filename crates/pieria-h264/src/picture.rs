//! A picture's samples and what its macroblocks leave for their neighbours, the deblocking
//! filter and later pictures: kinds, coded block patterns, QPs, counts of coefficients, intra
//! modes, motion vectors and references, each in a picture-wide grid.

use pieria_core::{Error, Limits};

use crate::tables::BLOCK_XY;

/// A picture's planes at 8 bits, 4:2:0, in whole macroblocks, with no padding.
#[derive(Debug, Clone, Default)]
pub(crate) struct Planes {
    pub(crate) y: Vec<u8>,
    pub(crate) cb: Vec<u8>,
    pub(crate) cr: Vec<u8>,
    /// The luma width and height in samples.
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl Planes {
    /// Planes of `mbs_x` by `mbs_y` macroblocks, each held within `limits`, all `fill`.
    pub(crate) fn new(
        mbs_x: usize,
        mbs_y: usize,
        fill: u8,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let (width, height) = (mbs_x * 16, mbs_y * 16);
        let luma = limits.allocation((width * height) as u64, 0)?;
        let chroma = luma / 4;
        Ok(Self {
            y: vec![fill; luma],
            cb: vec![fill; chroma],
            cr: vec![fill; chroma],
            width,
            height,
        })
    }
}

/// How a macroblock was coded, as its neighbours' contexts and the deblocking filter ask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Not decoded in this picture (yet).
    #[default]
    None,
    /// Intra_4x4.
    I4x4,
    /// Intra_8x8.
    I8x8,
    /// Intra_16x16.
    I16x16,
    /// I_PCM.
    Pcm,
    /// P_Skip.
    PSkip,
    /// B_Skip.
    BSkip,
    /// B_Direct_16x16.
    BDirect,
    /// Any other inter macroblock.
    Inter,
}

impl Kind {
    pub(crate) fn intra(self) -> bool {
        matches!(self, Self::I4x4 | Self::I8x8 | Self::I16x16 | Self::Pcm)
    }

    pub(crate) fn skip(self) -> bool {
        matches!(self, Self::PSkip | Self::BSkip)
    }
}

/// What one macroblock of the picture leaves behind.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MbInfo {
    /// The slice it was decoded in, counted from 1 in the picture; 0 for none yet.
    pub(crate) slice: u32,
    pub(crate) kind: Kind,
    /// `CodedBlockPatternLuma` in the low four bits, `CodedBlockPatternChroma` above them.
    pub(crate) cbp: u8,
    /// `QPY`.
    pub(crate) qp: u8,
    pub(crate) transform_8x8: bool,
    /// `intra_chroma_pred_mode`.
    pub(crate) chroma_mode: u8,
    /// CABAC's `coded_block_flag` of the DC blocks: bit 0 luma (Intra_16x16), 1 Cb, 2 Cr.
    pub(crate) dc_coded: u8,
    /// The 8x8 blocks whose motion came from direct prediction, a bit each.
    pub(crate) direct: u8,
    /// The 4x4 luma blocks with nonzero coefficients, as the deblocking filter counts them:
    /// bit `4 * y + x`, and for 8x8 transforms all four of the block.
    pub(crate) nonzero: u16,
    /// The deblocking filter's settings of its slice: `disable_deblocking_filter_idc` and the
    /// two offsets, doubled.
    pub(crate) filter: (u8, i8, i8),
    /// The chroma QP offsets of its picture parameter set, Cb then Cr.
    pub(crate) chroma_offsets: [i8; 2],
    /// Whether it is a field macroblock: every macroblock of a field picture is one.
    pub(crate) field: bool,
}

/// Motion of a picture, kept with it as a reference for direct prediction: a vector per 4x4
/// block and list, and per 8x8 block and list the reference index and the reference's picture.
#[derive(Debug, Clone, Default)]
pub(crate) struct Motion {
    pub(crate) mv: Vec<[[i16; 2]; 2]>,
    pub(crate) refs: Vec<[i8; 2]>,
    /// Pictures referred to, by their numbers ([`crate::store::Stored::id`]); −1 for none.
    pub(crate) pics: Vec<[i32; 2]>,
}

impl Motion {
    /// Room for `mbs` macroblocks, none referring to anything, within `limits`.
    pub(crate) fn new(mbs: usize, limits: &Limits) -> Result<Self, Error> {
        let blocks = limits.elements((mbs * 16) as u64, 0)?;
        limits.allocation((blocks * 8) as u64, 0)?;
        Ok(Self {
            mv: vec![[[0; 2]; 2]; blocks],
            refs: vec![[-1; 2]; mbs * 4],
            pics: vec![[-1; 2]; mbs * 4],
        })
    }
}

/// The picture being decoded: its samples, and the grids its macroblocks fill.
#[derive(Debug, Default)]
pub(crate) struct Current {
    pub(crate) planes: Planes,
    pub(crate) motion: Motion,
    /// Macroblocks across and down.
    pub(crate) mbs_x: usize,
    pub(crate) mbs_y: usize,
    pub(crate) mbs: Vec<MbInfo>,
    /// Per 4x4 luma block: `TotalCoeff` of CAVLC, or CABAC's `coded_block_flag`.
    pub(crate) counts: Vec<u8>,
    /// Per 4x4 chroma block of Cb then Cr, two by two in each macroblock, likewise.
    pub(crate) chroma_counts: [Vec<u8>; 2],
    /// Per 4x4 luma block, `Intra4x4PredMode` or `Intra8x8PredMode`; 2 (DC) elsewhere.
    pub(crate) modes: Vec<u8>,
    /// Per 4x4 luma block and list, the magnitudes of `mvd`'s two parts, capped at 255.
    pub(crate) mvd: Vec<[[u8; 2]; 2]>,
}

impl Current {
    /// A picture of `mbs_x` by `mbs_y` macroblocks, within `limits`.
    pub(crate) fn new(mbs_x: usize, mbs_y: usize, limits: &Limits) -> Result<Self, Error> {
        let mbs = limits.elements((mbs_x * mbs_y) as u64, 0)?;
        Ok(Self {
            planes: Planes::new(mbs_x, mbs_y, 0, limits)?,
            motion: Motion::new(mbs, limits)?,
            mbs_x,
            mbs_y,
            mbs: vec![MbInfo::default(); mbs],
            counts: vec![0; mbs * 16],
            chroma_counts: [vec![0; mbs * 4], vec![0; mbs * 4]],
            modes: vec![2; mbs * 16],
            mvd: vec![[[0; 2]; 2]; mbs * 16],
        })
    }

    /// Starts a new picture in the same planes: no macroblock decoded.
    pub(crate) fn reset(&mut self) {
        self.mbs.fill(MbInfo::default());
    }

    /// The macroblock at `mb`.
    pub(crate) fn mb(&self, mb: usize) -> MbInfo {
        self.mbs.get(mb).copied().unwrap_or_default()
    }

    /// The width of the 4x4 grid.
    pub(crate) fn w4(&self) -> usize {
        self.mbs_x * 4
    }

    /// The macroblock holding 4x4 block (`x`, `y`) of the picture's grid, if it's in the
    /// picture and was decoded in slice `slice`, and the block's index in the grid. `before` is
    /// the `luma4x4BlkIdx` of the block being decoded in macroblock `current`: a block of that
    /// macroblock is there only if it comes before (6.4.11, "not yet decoded").
    pub(crate) fn block(
        &self,
        x: isize,
        y: isize,
        current: usize,
        before: u8,
        slice: u32,
    ) -> Option<(usize, usize)> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        if x >= self.w4() || y >= self.mbs_y * 4 {
            return None;
        }
        let mb = (y / 4) * self.mbs_x + x / 4;
        if mb == current {
            let index = crate::tables::BLOCK_INDEX
                .get((y % 4) * 4 + x % 4)
                .copied()?;
            if index >= before {
                return None;
            }
        } else if self.mbs.get(mb)?.slice != slice {
            return None;
        }
        Some((mb, y * self.w4() + x))
    }
}

impl Current {
    /// The index of chroma 4x4 block (`x`, `y`) of the picture's chroma grid (two by two in a
    /// macroblock), if it's in the picture and in macroblock `current` or one decoded in slice
    /// `slice`. Only blocks left of and above a block are asked for, which come before it in
    /// its own macroblock.
    pub(crate) fn chroma_block(
        &self,
        x: isize,
        y: isize,
        current: usize,
        slice: u32,
    ) -> Option<usize> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        if x >= self.mbs_x * 2 || y >= self.mbs_y * 2 {
            return None;
        }
        let mb = (y / 2) * self.mbs_x + x / 2;
        if mb != current && self.mbs.get(mb)?.slice != slice {
            return None;
        }
        Some(y * self.mbs_x * 2 + x)
    }

    /// The macroblock left of `mb` (`mbAddrA`) or above it (`mbAddrB`), if decoded in slice
    /// `slice` (6.4.9).
    pub(crate) fn neighbour(&self, mb: usize, above: bool, slice: u32) -> Option<usize> {
        let n = if above {
            mb.checked_sub(self.mbs_x)?
        } else {
            if mb.is_multiple_of(self.mbs_x) {
                return None;
            }
            mb - 1
        };
        (self.mbs.get(n)?.slice == slice).then_some(n)
    }
}

/// Where 4x4 block `blk` of macroblock `mb` lies in the picture's 4x4 grid, as (x, y).
pub(crate) fn block_xy(mbs_x: usize, mb: usize, blk: usize) -> (usize, usize) {
    let (bx, by) = BLOCK_XY.get(blk).copied().unwrap_or((0, 0));
    (
        (mb % mbs_x) * 4 + usize::from(bx),
        (mb / mbs_x) * 4 + usize::from(by),
    )
}

#[cfg(test)]
mod tests;
