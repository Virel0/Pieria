//! Decoding an inter block (clause 8.3.6.2): its transform type and subblock pattern, the
//! coefficients of each coded subblock, inverse quantization and the inverse transforms.

use std::sync::LazyLock;

use crate::block::{Damaged, coefficients};
use crate::pic::Pic;
use crate::simd;
use crate::state::Quant;
use crate::tables::scan;
use crate::tables::small::{TTMB_ROWS, Transform, TransformCode};
use crate::transform::Block;

/// Where each coefficient of each subblock goes in the 8 × 8 block, by coded order: the scan
/// tables of clause 11.9.2 laid over the block.
#[derive(Debug)]
pub(crate) struct Scans {
    pub(crate) t8x8: [u8; 64],
    /// Top and bottom. A subblock smaller than 64 has zeros after its places.
    t8x4: [[u8; 64]; 2],
    /// Left and right.
    t4x8: [[u8; 64]; 2],
    /// Top left, top right, bottom left, bottom right.
    t4x4: [[u8; 64]; 4],
}

impl Scans {
    fn new(t8x8: &[u8; 64], t8x4: &[u8; 32], t4x8: &[u8; 32], t4x4: &[u8; 16]) -> Self {
        // A scan's index is row × width + column within its subblock.
        let place = |order: &[u8], width: u8, x: u8, y: u8| {
            let mut places = [0; 64];
            for (to, &i) in places.iter_mut().zip(order) {
                *to = (i / width + y) * 8 + i % width + x;
            }
            places
        };
        Self {
            t8x8: *t8x8,
            t8x4: [place(t8x4, 8, 0, 0), place(t8x4, 8, 0, 4)],
            t4x8: [place(t4x8, 4, 0, 0), place(t4x8, 4, 4, 0)],
            t4x4: [
                place(t4x4, 4, 0, 0),
                place(t4x4, 4, 4, 0),
                place(t4x4, 4, 0, 4),
                place(t4x4, 4, 4, 4),
            ],
        }
    }
}

/// The scans of the Simple and Main profiles (tables 236 to 239).
pub(crate) static SIMPLE_MAIN: LazyLock<Scans> = LazyLock::new(|| {
    Scans::new(
        &scan::INTER_8X8,
        &scan::INTER_8X4,
        &scan::INTER_4X8,
        &scan::INTER_4X4,
    )
});

/// The Advanced profile's for progressive pictures (tables 236, 240, 241 and 239).
pub(crate) static ADVANCED: LazyLock<Scans> = LazyLock::new(|| {
    Scans::new(
        &scan::INTER_8X8,
        &scan::ADVANCED_8X4,
        &scan::ADVANCED_4X8,
        &scan::INTER_4X4,
    )
});

/// The Advanced profile's for interlaced pictures (tables 242 to 245).
pub(crate) static INTERLACE: LazyLock<Scans> = LazyLock::new(|| {
    Scans::new(
        &scan::INTERLACE_8X8,
        &scan::INTERLACE_8X4,
        &scan::INTERLACE_4X8,
        &scan::INTERLACE_4X4,
    )
});

/// How a macroblock's inter blocks learn their transforms (clause 8.3.5.6).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Transforms {
    /// What `TTMB` said, where the macroblock has one.
    pub(crate) ttmb: Option<TransformCode>,
    /// Whether an inter block of the macroblock was decoded already.
    started: bool,
}

/// A decoded inter block's transform, and which of its four 4 × 4 quarters belong to a subblock
/// with coefficients (bit 0 top left, 1 top right, 2 bottom left, 3 bottom right).
pub(crate) type Coded = (Transform, u8);

impl Pic<'_> {
    /// The index of the rate tables for the picture's `PQUANT`: below 5, 5 to 12, above.
    #[inline]
    fn rate(&self) -> usize {
        match self.h.pquant {
            0..=4 => 0,
            5..=12 => 1,
            _ => 2,
        }
    }

    /// Reads `TTMB` where the macroblock has one: its transforms aren't fixed for the picture
    /// and it has a coded inter block.
    pub(crate) fn read_ttmb(&mut self, any_coded: bool) -> Result<Transforms, Damaged> {
        let mut t = Transforms {
            ttmb: None,
            started: false,
        };
        if self.c.vstransform && !self.h.ttmbf && any_coded {
            let table = self.t.ttmb.get(self.rate()).ok_or(Damaged)?;
            let row = table.read(&mut self.bits).ok_or(Damaged)?;
            t.ttmb = TTMB_ROWS.get(row as usize).copied();
        }
        Ok(t)
    }

    /// Decodes a coded inter block quantized with `q`, whose scans are `scans`: its residual
    /// into `block`, which is all zeros.
    pub(crate) fn inter_block(
        &mut self,
        t: &mut Transforms,
        q: Quant,
        scans: &Scans,
        block: &mut Block,
    ) -> Result<Coded, Damaged> {
        let first = !std::mem::replace(&mut t.started, true);
        // The transform, and its halves' pattern where a code gave it.
        let (transform, pattern) = match t.ttmb {
            None if self.c.vstransform && self.h.ttmbf => {
                let all = [
                    Transform::T8x8,
                    Transform::T8x4,
                    Transform::T4x8,
                    Transform::T4x4,
                ];
                let transform = all.get(usize::from(self.h.ttfrm & 3)).copied();
                (transform.unwrap_or_default(), None)
            }
            None => (Transform::T8x8, None),
            Some(code) if first => (code.transform, Some(code.pattern)),
            Some(code) if code.macroblock => (code.transform, None),
            Some(_) => {
                let table = self.t.ttblk.get(self.rate()).ok_or(Damaged)?;
                let row = table.read(&mut self.bits).ok_or(Damaged)?;
                let code = TTMB_ROWS.get(row as usize).ok_or(Damaged)?;
                // A stream made before the standard codes the halves' pattern after
                // `TTBLK` again, as `SUBBLKPAT` (docs/observations/vc1-early-streams.md).
                let halves = matches!(code.transform, Transform::T8x4 | Transform::T4x8);
                let pattern = if self.c.early && halves {
                    None
                } else {
                    Some(code.pattern)
                };
                (code.transform, pattern)
            }
        };
        // Which subblocks are coded, the first in the highest bit.
        let (count, coded) = match (transform, pattern) {
            (Transform::T8x8, _) => (1, 1),
            (Transform::T4x4, _) => {
                let table = self.t.subblkpat.get(self.rate()).ok_or(Damaged)?;
                (4, table.read(&mut self.bits).ok_or(Damaged)? + 1)
            }
            (_, Some(p)) => (2, u32::from(p)),
            // Table 68: 0b both, 10b the bottom or right one, 11b the top or left one.
            (_, None) if !self.bits.bit() => (2, 3),
            (_, None) if self.bits.bit() => (2, 2),
            (_, None) => (2, 1),
        };
        let quarters = self.inter_residual(transform, (count, coded), q, scans, block)?;
        Ok((transform, quarters))
    }

    /// Decodes the subblocks `coded` (of `count`, the first in the highest bit) of a block of
    /// `transform`.
    #[inline(always)]
    fn inter_residual(
        &mut self,
        transform: Transform,
        (count, coded): (usize, u32),
        q: Quant,
        scans: &Scans,
        block: &mut Block,
    ) -> Result<u8, Damaged> {
        let set = self.t.coding_set(false, self.h.transacfrm, self.h.pqindex);
        let (double, add) = (
            i32::from(q.double),
            if self.h.uniform {
                0
            } else {
                i32::from(q.mquant)
            },
        );
        let mut quarters = 0u8;
        for sub in 0..count {
            if coded >> (count - 1 - sub) & 1 == 0 {
                continue;
            }
            let (order, x, y, w, h, mask): (&[u8; 64], _, _, _, _, u8) = match transform {
                Transform::T8x8 => (&scans.t8x8, 0, 0, 8, 8, 15),
                Transform::T8x4 => {
                    let order = scans.t8x4.get(sub).ok_or(Damaged)?;
                    (order, 0, sub * 4, 8, 4, 3 << (sub * 2))
                }
                Transform::T4x8 => {
                    let order = scans.t4x8.get(sub).ok_or(Damaged)?;
                    (order, sub * 4, 0, 4, 8, 5 << sub)
                }
                Transform::T4x4 => {
                    let order = scans.t4x4.get(sub).ok_or(Damaged)?;
                    (order, (sub & 1) * 4, (sub >> 1) * 4, 4, 4, 1 << sub)
                }
            };
            quarters |= mask;
            coefficients(&mut self.bits, set, &mut self.esc, 0, w * h, |i, level| {
                let at = order.get(i & 63).copied().map_or(0, usize::from);
                if let Some(v) = block.get_mut(at & 63) {
                    *v = (level * double + level.signum() * add) as i16;
                }
            })?;

            simd::inverse(block, x, y, w, h);
        }
        Ok(quarters)
    }
}
