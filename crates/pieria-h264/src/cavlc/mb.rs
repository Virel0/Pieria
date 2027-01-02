//! The macroblock layer's syntax elements as CAVLC slices code them (ITU-T H.264, 7.3.5 with
//! the descriptors of 7.2): Exp-Golomb codes, fixed-length fields, and residual blocks whose
//! tables follow the counts of the blocks around them (9.2.1).

use std::marker::PhantomData;

use crate::bits::Bits;
use crate::error::Corrupt;
use crate::layer::{Block, Entropy, Here, Levels};
use crate::picture::{Current, Layout, Raster};
use crate::residual::{Counts, Place};
use crate::sample::Sample;
use crate::slice::{Slice, SliceKind};
use crate::tables::CBP_CODES;

/// A CAVLC slice's reader.
#[derive(Debug)]
pub(crate) struct Cavlc<'a, L = Raster> {
    pub(crate) bits: Bits<'a>,
    /// The counts of the macroblock being read and of the blocks beside it, and where the
    /// macroblock's own go in the picture's grids.
    near: Counts,
    place: Option<Place>,
    /// How the picture's macroblocks lie ([`Layout`]).
    layout: PhantomData<L>,
}

impl<'a, L: Layout> Cavlc<'a, L> {
    pub(crate) fn new(bits: Bits<'a>, _kind: SliceKind) -> Self {
        Self {
            bits,
            near: Counts::default(),
            place: None,
            layout: PhantomData,
        }
    }
}

/// A block that isn't there, among the counts around a macroblock: no count is as large.
const ABSENT: u8 = 0x80;

/// `nC` from the counts of the blocks left and above (9.2.1): their mean, rounded up, or the
/// count of the one that is there, or 0.
#[inline(always)]
fn mean((left, above): (u8, u8)) -> i32 {
    let (a, b) = (i32::from(left), i32::from(above));
    match (left == ABSENT, above == ABSENT) {
        (false, false) => (a + b + 1) >> 1,
        (false, true) => a,
        (true, false) => b,
        (true, true) => 0,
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
        _: &Current,
        _: Here,
        block: Block,
        out: Levels<'_, L::S>,
        max: usize,
    ) -> Result<u8, Corrupt> {
        let nc = match block {
            Block::LumaDc => mean(self.near.luma_beside(0)),
            Block::LumaAc(blk) | Block::Luma4x4(blk) => mean(self.near.luma_beside(blk)),
            Block::ChromaDc(_) => -1,
            Block::ChromaAc(comp, blk) => mean(self.near.chroma_beside(comp, blk)),
            Block::Luma8x8(_) => return Err(Corrupt),
        };
        super::residual_block_into(&mut self.bits, nc, max, out)
    }

    fn begin(&mut self, pic: &Current, at: Here, place: Place, (cbp, i16): (u8, bool)) {
        // Blocks a macroblock doesn't code ask for none beside them: luma blocks are there
        // with a bit of the pattern or Intra_16x16's DC, chroma AC blocks with pattern 2.
        let which = (i16 || cbp & 15 != 0, cbp >> 4 == 2);
        self.near = Counts::gather::<L>(pic, at, ABSENT, which);
        self.place = Some(place);
    }

    fn counted(&mut self, _: &mut Current, _: Place, blk: usize, n: u8) {
        self.near.set_luma(blk as u8, n);
    }

    fn chroma_counted(&mut self, _: &mut Current, _: Place, (comp, blk): (usize, usize), n: u8) {
        self.near.set_chroma(comp as u8, blk as u8, n);
    }

    fn end(&mut self, pic: &mut Current) {
        if let Some(place) = self.place.take() {
            self.near.store(pic, place);
        }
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
