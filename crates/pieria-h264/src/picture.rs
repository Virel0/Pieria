//! A picture's samples and what its macroblocks leave for their neighbours, the deblocking
//! filter and later pictures: kinds, coded block patterns, QPs, counts of coefficients, intra
//! modes, motion vectors and references, each in a picture-wide grid.

use std::marker::PhantomData;

use pieria_core::{Error, Limits};

use crate::mc::Scratch;
use crate::sample::Kept;
use crate::tables::BLOCK_XY;

mod beside;
mod planes;
mod whole;

pub(crate) use beside::within;
pub(crate) use planes::{Planes, held};
pub(crate) use whole::{DC_MODES, NO_COUNTS};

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
    /// `QPY`: below 0, down to `-QpBdOffsetY`, only above 8 bits.
    pub(crate) qp: i8,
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
    /// How finely its motion is known to be split.
    pub(crate) split: Split,
}

/// How finely a macroblock's motion is split, as far as its decoding told: what the deblocking
/// filter and inter prediction needn't compare block by block.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Split {
    /// Each 4x4 block may have its own.
    #[default]
    Fours,
    /// Each 8x8 block has one.
    Eights,
    /// The macroblock has one, or none ([`Current::set_motion`]).
    Whole,
}

/// Motion of a picture, kept with it as a reference for direct prediction: a vector per 4x4
/// block and list, and per 8x8 block and list the reference index and the reference's picture.
#[derive(Debug, Clone, Default)]
pub(crate) struct Motion {
    pub(crate) mv: Vec<[[i16; 2]; 2]>,
    pub(crate) refs: Vec<[i8; 2]>,
    /// Pictures referred to, by their numbers ([`crate::store::key`]); −1 for none.
    pub(crate) pics: Vec<[i32; 2]>,
    /// Per macroblock, whether it is a field macroblock: direct prediction from an MBAFF frame
    /// reads it (table 8-8).
    pub(crate) fields: Vec<bool>,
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
            fields: vec![false; mbs],
        })
    }
}

/// The picture being decoded: its samples, and the grids its macroblocks fill.
#[derive(Debug, Default)]
pub(crate) struct Current {
    pub(crate) planes: Planes,
    /// Bits per sample.
    pub(crate) bits: u32,
    pub(crate) motion: Motion,
    /// Room for inter prediction.
    pub(crate) scratch: Scratch,
    /// Macroblocks across and down.
    pub(crate) mbs_x: usize,
    pub(crate) mbs_y: usize,
    /// The macroblock being decoded, its column and its row ([`Current::enter`]).
    here: (usize, usize, usize),
    pub(crate) mbs: Vec<MbInfo>,
    /// Per 4x4 luma block: `TotalCoeff` of CAVLC, or CABAC's `coded_block_flag`.
    pub(crate) counts: Vec<u8>,
    /// Per 4x4 chroma block of Cb then Cr, two by two in each macroblock, likewise.
    pub(crate) chroma_counts: [Vec<u8>; 2],
    /// Per 4x4 luma block, `Intra4x4PredMode` or `Intra8x8PredMode`; 2 (DC) elsewhere.
    pub(crate) modes: Vec<u8>,
    /// Per 4x4 luma block and list, the magnitudes of `mvd`'s two parts, capped at 255.
    pub(crate) mvd: Vec<[[u8; 2]; 2]>,
    /// Per macroblock, which of its places in the grids are as [`Current::set_bare`] leaves them,
    /// from this picture or one before: its counts ([`whole::NO_COUNTS`]) and its modes
    /// ([`whole::DC_MODES`]), which most macroblocks of a film leave alone.
    bare: Vec<u8>,
    /// Whether the picture is an MBAFF frame, whose macroblocks come in pairs: the grids then
    /// hold each pair's top macroblock above its bottom one ([`crate::neighbours`]).
    pub(crate) mbaff: bool,
    /// In an MBAFF frame, what the macroblock being decoded found around it.
    pub(crate) seen: crate::neighbours::Seen,
}

impl Current {
    /// A picture of `mbs_x` by `mbs_y` macroblocks at 8 bits, within `limits`.
    #[cfg(test)]
    pub(crate) fn new(mbs_x: usize, mbs_y: usize, limits: &Limits) -> Result<Self, Error> {
        Self::of::<u8>(mbs_x, mbs_y, limits)
    }

    /// A picture of `mbs_x` by `mbs_y` macroblocks of samples `S`, within `limits`.
    pub(crate) fn of<S: Kept>(mbs_x: usize, mbs_y: usize, limits: &Limits) -> Result<Self, Error> {
        let mbs = limits.elements((mbs_x * mbs_y) as u64, 0)?;
        Ok(Self {
            planes: Planes::new(mbs_x, mbs_y, S::default(), limits)?,
            bits: S::BITS,
            motion: Motion::new(mbs, limits)?,
            scratch: Scratch::default(),
            mbs_x,
            mbs_y,
            here: (0, 0, 0),
            mbs: vec![MbInfo::default(); mbs],
            counts: vec![0; mbs * 16],
            chroma_counts: [vec![0; mbs * 4], vec![0; mbs * 4]],
            modes: vec![2; mbs * 16],
            mvd: vec![[[0; 2]; 2]; mbs * 16],
            bare: vec![0; mbs],
            mbaff: false,
            seen: crate::neighbours::Seen::default(),
        })
    }

    /// Starts a new picture in the same planes, an MBAFF frame if `mbaff`: no macroblock
    /// decoded.
    pub(crate) fn reset(&mut self, mbaff: bool) {
        self.mbs.fill(MbInfo::default());
        self.mbaff = mbaff;
        self.seen.forget();
    }

    /// The grid index of the macroblock at address `addr`: the address itself, or in an MBAFF
    /// frame its pair's place with the bottom macroblock a grid row below the top.
    pub(crate) fn grid(&self, addr: usize) -> usize {
        if !self.mbaff {
            return addr;
        }
        let (pair, w) = (addr / 2, self.mbs_x.max(1));
        (2 * (pair / w) + addr % 2) * w + pair % w
    }

    /// Where macroblock `g`'s samples lie in a plane of `width` samples a line and blocks of
    /// `n` samples (16 for luma, 8 for chroma): its first sample, and the distance between its
    /// lines; a field macroblock of an MBAFF frame takes every other line of its pair.
    pub(crate) fn place(&self, g: usize, width: usize, n: usize) -> (usize, usize) {
        let (x, row) = self.column_row(g);
        if self.mbaff && self.mb(g).field {
            let line = (row / 2) * 2 * n + row % 2;
            return (line * width + x * n, 2 * width);
        }
        (row * n * width + x * n, width)
    }

    /// [`Current::place_in`] within the planes as held: taken from the window's first row.
    #[inline]
    pub(crate) fn held_in<L: Layout>(&self, g: usize, width: usize, n: usize) -> (usize, usize) {
        let (at, stride) = self.place_in::<L>(g, width, n);
        (held(at, self.planes.base(width, n)), stride)
    }

    /// Holds the rows macroblock `mb` writes: its own, and in an MBAFF frame its pair's.
    #[inline]
    pub(crate) fn cover(&mut self, mb: usize) {
        self.enter(mb);
        if !self.planes.holds(mb) {
            self.cover_more(mb);
        }
    }

    /// What [`Current::cover`] does where the rows aren't held yet.
    #[inline(never)]
    fn cover_more(&mut self, mb: usize) {
        let (_, row) = self.column_row(mb);
        let end = if self.mbaff { (row | 1) + 1 } else { row + 1 };
        self.planes.cover(end);
    }

    /// Notes that macroblock `mb` is decoded next: its column and row are worked out here, by a
    /// division only where it doesn't follow the one before.
    #[inline]
    pub(crate) fn enter(&mut self, mb: usize) {
        let (last, x, y) = self.here;
        self.here = if mb == last {
            return;
        } else if mb == last + 1 && x + 1 < self.mbs_x {
            (mb, x + 1, y)
        } else {
            let (x, y) = self.column_row(mb);
            (mb, x, y)
        };
    }

    /// The column and the row of macroblock `mb` in the grid: known for the one being decoded
    /// ([`Current::enter`]), whose place is asked for a dozen times, worked out for others.
    #[inline(always)]
    pub(crate) fn column_row(&self, mb: usize) -> (usize, usize) {
        let (here, x, y) = self.here;
        if mb == here {
            debug_assert_eq!((x, y), (mb % self.mbs_x.max(1), mb / self.mbs_x.max(1)));
            return (x, y);
        }
        let w = self.mbs_x.max(1);
        (mb % w, mb / w)
    }

    /// The top-left 4x4 block of macroblock `mb` in the grid.
    #[inline(always)]
    pub(crate) fn first_block(&self, mb: usize) -> (usize, usize) {
        let (x, y) = self.column_row(mb);
        (4 * x, 4 * y)
    }

    /// The macroblock at `mb`.
    pub(crate) fn mb(&self, mb: usize) -> MbInfo {
        self.mbs.get(mb).copied().unwrap_or_default()
    }

    /// [`Current::place`] in a picture of layout `L`: in raster order, by its address alone.
    #[inline]
    pub(crate) fn place_in<L: Layout>(&self, g: usize, width: usize, n: usize) -> (usize, usize) {
        if L::PAIRS {
            return self.place(g, width, n);
        }
        let (x, row) = self.column_row(g);
        (row * n * width + x * n, width)
    }

    /// The width of the 4x4 grid.
    pub(crate) fn w4(&self) -> usize {
        self.mbs_x * 4
    }

    /// The macroblock holding 4x4 block (`x`, `y`) of the picture's grid, if it's in the
    /// picture and was decoded in slice `slice`, and the block's index in the grid. `before` is
    /// the `luma4x4BlkIdx` of the block being decoded in macroblock `current`: a block of that
    /// macroblock is there only if it comes before (6.4.11, "not yet decoded"). In an MBAFF
    /// frame (`L` is [`Pairs`]), (`x`, `y`) is taken relative to `current`'s place in the grid.
    #[inline]
    pub(crate) fn block<L: Layout>(
        &self,
        x: isize,
        y: isize,
        current: usize,
        before: u8,
        slice: u32,
    ) -> Option<(usize, usize)> {
        let (mb, x, y) = self.block_at::<L>(x, y, current, before, slice)?;
        Some((mb, y * self.w4() + x))
    }

    /// [`Current::block`], giving the block's place in the grid (x, y) rather than its index.
    #[inline]
    pub(crate) fn block_at<L: Layout>(
        &self,
        x: isize,
        y: isize,
        current: usize,
        before: u8,
        slice: u32,
    ) -> Option<(usize, usize, usize)> {
        if L::PAIRS {
            return self.block_in_pairs((x, y, false), current, before, slice);
        }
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
        Some((mb, x, y))
    }

    /// [`Current::block_at`] for the block above and left of a block, `D` (6.4.11.4 and
    /// 6.4.11.7): (`x`, `y`) is that block, whose bottom right sample is the location asked
    /// for. In an MBAFF frame this differs from asking for its top left sample.
    #[inline]
    pub(crate) fn corner<L: Layout>(
        &self,
        x: isize,
        y: isize,
        current: usize,
        before: u8,
        slice: u32,
    ) -> Option<(usize, usize, usize)> {
        if L::PAIRS {
            return self.block_in_pairs((x, y, true), current, before, slice);
        }
        self.block_at::<L>(x, y, current, before, slice)
    }

    /// [`Current::block_at`] in an MBAFF frame: the block found by the neighbouring locations
    /// of MBAFF frames from its top left sample, or its bottom right one where `corner`.
    #[inline(never)]
    fn block_in_pairs(
        &self,
        (x, y, corner): (isize, isize, bool),
        current: usize,
        before: u8,
        slice: u32,
    ) -> Option<(usize, usize, usize)> {
        let w = self.mbs_x.max(1);
        let (gx, gy) = (current % w, current / w);
        let (rx, ry) = (x - (gx * 4) as isize, y - (gy * 4) as isize);
        if (0..4).contains(&rx) && (0..4).contains(&ry) {
            let index = crate::tables::BLOCK_INDEX
                .get((ry * 4 + rx) as usize)
                .copied()?;
            if index >= before {
                return None;
            }
            return Some((current, gx * 4 + rx as usize, gy * 4 + ry as usize));
        }
        let last = if corner { 3 } else { 0 };
        let edge = |r: isize| if r < 0 { -1 } else { r * 4 + last };
        let find = || {
            let at = (edge(rx), edge(ry));
            let (n, xw, yw) =
                crate::neighbours::locate_at(self, (current, gx, gy), at, (16, 16), slice)?;
            Some((n, n % w * 4 + xw as usize / 4, n / w * 4 + yw as usize / 4))
        };
        // Every place left of a row of blocks, above a column, above left and above right is
        // asked for again and again; the block found there doesn't depend on `corner` but
        // left of a row, as `edge` takes every place before the macroblock to its last line.
        use crate::neighbours::seen;
        let slot = match (rx, ry) {
            (..0, 0..4) => seen::LEFT + 2 * ry as usize + usize::from(corner),
            (..0, ..0) => seen::ABOVE_LEFT,
            (0..4, ..0) => seen::ABOVE + rx as usize,
            (4, ..0) => seen::ABOVE_RIGHT,
            _ => return find(),
        };
        let key = (current, slice, self.mb(current).field);
        self.seen.get(key, slot, find)
    }
}

impl Current {
    /// The macroblock holding chroma 4x4 block (`x`, `y`) of the picture's chroma grid (two by
    /// two in a macroblock) and the block's index in that grid, if it's in the picture and in
    /// macroblock `current` or one decoded in slice `slice`. Only blocks left of and above a
    /// block are asked for, which come before it in its own macroblock.
    #[inline]
    pub(crate) fn chroma_block<L: Layout>(
        &self,
        x: isize,
        y: isize,
        current: usize,
        slice: u32,
    ) -> Option<(usize, usize)> {
        if L::PAIRS {
            return self.chroma_block_in_pairs(x, y, current, slice);
        }
        let w = self.mbs_x;
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        if x >= w * 2 || y >= self.mbs_y * 2 {
            return None;
        }
        let mb = (y / 2) * w + x / 2;
        if mb != current && self.mbs.get(mb)?.slice != slice {
            return None;
        }
        Some((mb, y * w * 2 + x))
    }

    /// [`Current::chroma_block`] in an MBAFF frame, as [`Current::block`] finds blocks there.
    #[inline(never)]
    fn chroma_block_in_pairs(
        &self,
        x: isize,
        y: isize,
        current: usize,
        slice: u32,
    ) -> Option<(usize, usize)> {
        let w = self.mbs_x.max(1);
        let (gx, gy) = (current % w, current / w);
        let (rx, ry) = (x - (gx * 2) as isize, y - (gy * 2) as isize);
        if rx >= 0 && ry >= 0 {
            return Some((
                current,
                (gy * 2 + ry as usize) * w * 2 + gx * 2 + rx as usize,
            ));
        }
        let find = || {
            let edge = |r: isize| if r < 0 { -1 } else { r * 4 };
            let at = (edge(rx), edge(ry));
            let (n, xw, yw) =
                crate::neighbours::locate_at(self, (current, gx, gy), at, (8, 8), slice)?;
            let (bx, by) = (n % w * 2 + xw as usize / 4, n / w * 2 + yw as usize / 4);
            Some((n, by * w * 2 + bx, 0))
        };
        use crate::neighbours::seen;
        let slot = match (rx, ry) {
            (..0, 0..2) => seen::CHROMA_LEFT + ry as usize,
            (0..2, ..0) => seen::CHROMA_ABOVE + rx as usize,
            _ => return find().map(|(n, i, _)| (n, i)),
        };
        let key = (current, slice, self.mb(current).field);
        self.seen.get(key, slot, find).map(|(n, i, _)| (n, i))
    }

    /// The macroblock left of `mb` (`mbAddrA`) or above it (`mbAddrB`), if decoded in slice
    /// `slice` (6.4.9, or in MBAFF frames 6.4.11.1).
    #[inline]
    pub(crate) fn neighbour<L: Layout>(&self, mb: usize, above: bool, slice: u32) -> Option<usize> {
        if L::PAIRS {
            return self.neighbour_in_pairs(mb, above, slice);
        }
        let n = if above {
            mb.checked_sub(self.mbs_x)?
        } else {
            if self.column_row(mb).0 == 0 {
                return None;
            }
            mb - 1
        };
        (self.mbs.get(n)?.slice == slice).then_some(n)
    }

    /// [`Current::neighbour`] in an MBAFF frame.
    #[inline(never)]
    fn neighbour_in_pairs(&self, mb: usize, above: bool, slice: u32) -> Option<usize> {
        use crate::neighbours::{locate, seen};
        let at = if above { (0, -1) } else { (-1, 0) };
        let key = (mb, slice, self.mb(mb).field);
        // `mbAddrA` and `mbAddrB` hold the first block left of the macroblock and the first
        // above it (6.4.11.1's location is the block's): that block is found and kept, as the
        // blocks' own lookups keep it, and serves both.
        let find = || {
            let first = if above { seen::ABOVE } else { seen::LEFT };
            let block = self.seen.get(key, first, || {
                let w = self.mbs_x.max(1);
                let (n, xw, yw) = locate(self, mb, at, (16, 16), slice)?;
                Some((n, n % w * 4 + xw as usize / 4, n / w * 4 + yw as usize / 4))
            });
            let found = block.map(|(n, ..)| (n, 0, 0));
            debug_assert_eq!(
                found,
                locate(self, mb, at, (16, 16), slice).map(|(n, ..)| (n, 0, 0))
            );
            found
        };
        let slot = seen::MB_LEFT + usize::from(above);
        self.seen.get(key, slot, find).map(|(n, ..)| n)
    }
}

/// How a picture's macroblocks lie, as the lookups of neighbouring blocks see them: in raster
/// order ([`Raster`], frames and fields), or in pairs ([`Pairs`], MBAFF frames), and what its
/// samples are. A picture's slices are decoded by code made apart for each, so the lookups of
/// one hold no test of the other, and the code for one bit depth none of another's.
pub(crate) trait Layout {
    /// Whether macroblocks come in pairs.
    const PAIRS: bool;
    /// The picture's samples.
    type S: Kept;
}

/// Macroblocks in raster order.
#[derive(Debug)]
pub(crate) struct Raster<S = u8>(PhantomData<S>);

/// Macroblocks in pairs: an MBAFF frame.
#[derive(Debug)]
pub(crate) struct Pairs<S = u8>(PhantomData<S>);

impl<S: Kept> Layout for Raster<S> {
    const PAIRS: bool = false;
    type S = S;
}

impl<S: Kept> Layout for Pairs<S> {
    const PAIRS: bool = true;
    type S = S;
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
