//! The macroblock layer's syntax elements as CAVLC slices code them (ITU-T H.264, 7.3.5 with
//! the descriptors of 7.2): Exp-Golomb codes, fixed-length fields, and residual blocks whose
//! tables follow the counts of the blocks around them (9.2.1).

use std::marker::PhantomData;

use crate::bits::Bits;
use crate::error::Corrupt;
use crate::layer::{Block, Entropy, Here, Levels};
use crate::picture::{Current, Layout, Raster, block_xy};
use crate::sample::Sample;
use crate::slice::{Slice, SliceKind};
use crate::tables::CBP_CODES;

/// A CAVLC slice's reader.
#[derive(Debug)]
pub(crate) struct Cavlc<'a, L = Raster> {
    pub(crate) bits: Bits<'a>,
    /// How the picture's macroblocks lie ([`Layout`]).
    layout: PhantomData<L>,
}

impl<'a, L: Layout> Cavlc<'a, L> {
    pub(crate) fn new(bits: Bits<'a>, _kind: SliceKind) -> Self {
        Self {
            bits,
            layout: PhantomData,
        }
    }

    /// `nC` of a luma 4x4 block at (`x`, `y`) of the picture's grid, the `blk`-th of
    /// macroblock `at.mb` (9.2.1): the mean of the counts of the blocks left and above. A
    /// neighbour inside the macroblock comes before the block (6.4.11.4), so its count is read
    /// from the grid next to the block's without looking the block up.
    fn luma_nc(&self, pic: &Current, at: Here, (x, y): (usize, usize), blk: u8) -> i32 {
        let count = |i: Option<usize>| i.and_then(|i| pic.counts.get(i)).map(|&n| i32::from(n));
        let near = |back: usize| count((y * pic.w4() + x).checked_sub(back));
        let left = if x % 4 != 0 {
            near(1)
        } else {
            count(pic.left_of::<L>(at, y % 4))
        };
        let above = if y % 4 != 0 {
            near(pic.w4())
        } else {
            count(pic.above::<L>(at, x % 4))
        };
        let looked_up = |nx, ny| {
            pic.block::<L>(nx, ny, at.mb, blk, at.slice)
                .and_then(|(_, i)| pic.counts.get(i))
                .map(|&n| i32::from(n))
        };
        let (xi, yi) = (x as isize, y as isize);
        debug_assert_eq!(
            (left, above),
            (looked_up(xi - 1, yi), looked_up(xi, yi - 1)),
            "a neighbour read from the grid and looked up"
        );
        mean(left, above)
    }

    /// `nC` of chroma 4x4 block `blk` of component `comp`: as [`Cavlc::luma_nc`], in the
    /// component's grid.
    fn chroma_nc(pic: &Current, at: Here, comp: u8, blk: u8) -> i32 {
        let (col, row) = (usize::from(blk % 2), usize::from(blk / 2));
        let (x, y) = (at.first.0 / 2 + col, at.first.1 / 2 + row);
        let grid = pic.chroma_counts.get(usize::from(comp));
        let count = |i: Option<usize>| Some(i32::from(*grid.and_then(|g| g.get(i?))?));
        let w2 = pic.mbs_x * 2;
        let near = |back: usize| count((y * w2 + x).checked_sub(back));
        let left = if col != 0 {
            near(1)
        } else {
            count(pic.chroma_left_of::<L>(at, row))
        };
        let above = if row != 0 {
            near(w2)
        } else {
            count(pic.chroma_above::<L>(at, col))
        };
        let looked_up = |nx, ny| {
            let (_, i) = pic.chroma_block::<L>(nx, ny, at.mb, at.slice)?;
            grid.and_then(|g| g.get(i)).map(|&n| i32::from(n))
        };
        let (xi, yi) = (x as isize, y as isize);
        debug_assert_eq!(
            (left, above),
            (looked_up(xi - 1, yi), looked_up(xi, yi - 1)),
            "a chroma neighbour read from the grid and looked up"
        );
        mean(left, above)
    }
}

/// `nC` from the counts of the blocks left and above, where there are any (9.2.1).
fn mean(a: Option<i32>, b: Option<i32>) -> i32 {
    match (a, b) {
        (Some(a), Some(b)) => (a + b + 1) >> 1,
        (Some(n), None) | (None, Some(n)) => n,
        (None, None) => 0,
    }
}

impl<L: Layout> Entropy for Cavlc<'_, L> {
    type L = L;

    fn mb_type(&mut self, _: &Slice<'_>, _: &Current, _: Here) -> Result<u32, Corrupt> {
        Ok(self.bits.ue())
    }

    fn sub_mb_type(&mut self, _: &Slice<'_>) -> Result<u32, Corrupt> {
        Ok(self.bits.ue())
    }

    fn transform_8x8(&mut self, _: &Current, _: Here) -> Result<bool, Corrupt> {
        Ok(self.bits.bit())
    }

    fn intra_mode(&mut self) -> Result<Option<u8>, Corrupt> {
        if self.bits.bit() {
            return Ok(None);
        }
        Ok(Some(self.bits.read(3) as u8))
    }

    fn chroma_mode(&mut self, _: &Current, _: Here) -> Result<u8, Corrupt> {
        u8::try_from(self.bits.ue()).map_err(|_| Corrupt)
    }

    fn ref_idx(
        &mut self,
        _: &Current,
        _: Here,
        _: usize,
        _: (usize, usize, u8),
        count: u32,
    ) -> Result<u32, Corrupt> {
        // te(v) with cMax = count − 1: one inverted bit when that is 1.
        let v = if count == 2 {
            u32::from(!self.bits.bit())
        } else {
            self.bits.ue()
        };
        if v >= count {
            return Err(Corrupt);
        }
        Ok(v)
    }

    fn mvd(
        &mut self,
        _: &Current,
        _: Here,
        _: usize,
        _: (usize, usize, u8),
    ) -> Result<[i32; 2], Corrupt> {
        let x = self.bits.se();
        let y = self.bits.se();
        Ok([x, y])
    }

    fn cbp(&mut self, _: &Current, _: Here, intra: bool) -> Result<u8, Corrupt> {
        let code = self.bits.ue() as usize;
        CBP_CODES
            .get(code)
            .map(|c| if intra { c[0] } else { c[1] })
            .ok_or(Corrupt)
    }

    fn qp_delta(&mut self) -> Result<i32, Corrupt> {
        Ok(self.bits.se())
    }

    fn residual(
        &mut self,
        pic: &Current,
        at: Here,
        block: Block,
        out: Levels<'_, L::S>,
        max: usize,
    ) -> Result<u8, Corrupt> {
        let nc = match block {
            Block::LumaDc => self.luma_nc(pic, at, at.block(0), 0),
            Block::LumaAc(blk) | Block::Luma4x4(blk) => {
                let xy = at.block(usize::from(blk));
                debug_assert_eq!(xy, block_xy(pic.mbs_x, at.mb, usize::from(blk)));
                self.luma_nc(pic, at, xy, blk)
            }
            Block::ChromaDc(_) => -1,
            Block::ChromaAc(comp, blk) => Self::chroma_nc(pic, at, comp, blk),
            Block::Luma8x8(_) => return Err(Corrupt),
        };
        super::residual_block_into(&mut self.bits, nc, max, out)
    }

    fn pcm(&mut self, samples: &mut [L::S; 384]) -> Result<(), Corrupt> {
        self.bits.align();
        for s in samples.iter_mut() {
            *s = L::S::of(self.bits.read(L::S::BITS) as i32);
        }
        if self.bits.overrun() {
            return Err(Corrupt);
        }
        Ok(())
    }

    fn cabac(&self) -> bool {
        false
    }
}
