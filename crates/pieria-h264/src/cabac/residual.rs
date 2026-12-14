//! `residual_block_cabac()` (ITU-T H.264, 7.3.5.3.3): a block's `coded_block_flag`, whose
//! context follows the neighbouring blocks (9.3.3.1.1.9), its significance map, and its levels
//! from the highest frequency down (9.3.3.1.3).

use super::{CONTEXTS, Cabac, Engine};
use crate::error::Corrupt;
use crate::layer::{Block, Here};
use crate::picture::{Current, Kind, block_xy};

/// `ctxIdxInc` of `significant_coeff_flag` in a frame 8x8 block by `levelListIdx` (table 9-43).
const SIG_8X8: [u8; 63] = [
    0, 1, 2, 3, 4, 5, 5, 4, 4, 3, 3, 4, 4, 4, 5, 5, 4, 4, 4, 4, 3, 3, 6, 7, 7, 7, 8, 9, 10, 9, 8,
    7, 7, 6, 11, 12, 13, 11, 6, 7, 8, 9, 14, 10, 9, 8, 6, 11, 12, 13, 11, 6, 9, 14, 10, 9, 11, 12,
    13, 11, 14, 10, 12,
];

/// `ctxIdxInc` of `significant_coeff_flag` in a field 8x8 block by `levelListIdx` (table 9-43).
const SIG_8X8_FIELD: [u8; 63] = [
    0, 1, 1, 2, 2, 3, 3, 4, 5, 6, 7, 7, 7, 8, 4, 5, 6, 9, 10, 10, 8, 11, 12, 11, 9, 9, 10, 10, 8,
    11, 12, 11, 9, 9, 10, 10, 8, 11, 12, 11, 9, 9, 10, 10, 8, 13, 13, 9, 9, 10, 10, 8, 13, 13, 9,
    9, 10, 10, 14, 14, 14, 14, 14,
];

/// How far the significance and last-significance contexts of field macroblocks' blocks lie
/// past those of frame macroblocks' (table 9-34): categories 0 to 4, then 5.
const FIELD_SHIFT: [usize; 2] = [277 - 105, 436 - 402];

/// `ctxIdxInc` of `last_significant_coeff_flag` in an 8x8 block by `levelListIdx` (table 9-43).
const LAST_8X8: [u8; 63] = [
    0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8,
];

/// A block category's `ctxBlockCat` and the offsets of its contexts (table 9-40):
/// `coded_block_flag`, the significance flags, and the levels.
fn category(block: Block) -> (u8, usize, usize, usize) {
    match block {
        Block::LumaDc => (0, 85, 105, 227),
        Block::LumaAc(_) => (1, 85 + 4, 105 + 15, 227 + 10),
        Block::Luma4x4(_) => (2, 85 + 8, 105 + 29, 227 + 20),
        Block::ChromaDc(_) => (3, 85 + 12, 105 + 44, 227 + 30),
        Block::ChromaAc(..) => (4, 85 + 16, 105 + 47, 227 + 39),
        Block::Luma8x8(_) => (5, 0, 402, 426),
    }
}

impl Cabac<'_> {
    /// `coded_block_flag`'s `condTermFlagN` for macroblock `n` (None where it isn't there) of
    /// block `block`, where `inner` gives the flag of the neighbouring block itself.
    fn coded_term(
        n: Option<usize>,
        pic: &Current,
        at: Here,
        inner: impl Fn(usize) -> bool,
    ) -> bool {
        let Some(n) = n else {
            return at.intra;
        };
        if pic.mb(n).kind == Kind::Pcm {
            return true;
        }
        inner(n)
    }

    /// `ctxIdxInc` of `coded_block_flag` (9.3.3.1.1.9).
    fn coded_inc(pic: &Current, at: Here, block: Block) -> usize {
        let terms = match block {
            Block::LumaDc | Block::ChromaDc(_) => {
                let bit = match block {
                    Block::ChromaDc(c) => 1 << (1 + c),
                    _ => 1,
                };
                let term = |above| {
                    let n = pic.neighbour(at.mb, above, at.slice);
                    Self::coded_term(n, pic, at, |n| {
                        let m = pic.mb(n);
                        let there = match block {
                            Block::LumaDc => m.kind == Kind::I16x16,
                            _ => !m.kind.skip() && m.cbp >> 4 != 0,
                        };
                        there && m.dc_coded & bit != 0
                    })
                };
                (term(false), term(true))
            }
            Block::LumaAc(blk) | Block::Luma4x4(blk) => {
                let (x, y) = block_xy(pic.mbs_x, at.mb, usize::from(blk));
                let term = |dx: isize, dy: isize| {
                    let found = pic.block(x as isize + dx, y as isize + dy, at.mb, blk, at.slice);
                    Self::coded_term(found.map(|(n, _)| n), pic, at, |_| {
                        found
                            .and_then(|(_, i)| pic.counts.get(i))
                            .is_some_and(|&c| c != 0)
                    })
                };
                (term(-1, 0), term(0, -1))
            }
            Block::ChromaAc(comp, blk) => {
                let x = ((at.mb % pic.mbs_x) * 2 + usize::from(blk % 2)) as isize;
                let y = ((at.mb / pic.mbs_x) * 2 + usize::from(blk / 2)) as isize;
                let grid = pic.chroma_counts.get(usize::from(comp));
                let term = |nx: isize, ny: isize| {
                    let found = pic.chroma_block(nx, ny, at.mb, at.slice);
                    let mb = found.map(|_| (ny as usize / 2) * pic.mbs_x + nx as usize / 2);
                    Self::coded_term(mb, pic, at, |_| {
                        found
                            .and_then(|i| grid.and_then(|g| g.get(i)))
                            .is_some_and(|&c| c != 0)
                    })
                };
                (term(x - 1, y), term(x, y - 1))
            }
            Block::Luma8x8(_) => (false, false),
        };
        usize::from(terms.0) + 2 * usize::from(terms.1)
    }

    /// Decodes one residual block of at most `max` coefficients, the one coded `i`-th into
    /// `out.0` at `out.1[i]`. Gives its `coded_block_flag` (1 for an 8x8 block, which has none
    /// and is coded). Its bins are decoded with the engine's registers held in a local.
    pub(super) fn residual_block(
        &mut self,
        pic: &Current,
        at: Here,
        block: Block,
        out: (&mut [i32], &[u8]),
        max: usize,
    ) -> Result<u8, Corrupt> {
        let (cat, coded_base, mut sig_base, abs_base) = category(block);
        let coded_ctx = coded_base + Self::coded_inc(pic, at, block);
        let field = pic.mb(at.mb).field;
        if field {
            sig_base += FIELD_SHIFT.get(usize::from(cat == 5)).copied().unwrap_or(0);
        }
        let mut e = self.engine();
        let result = block_bins(
            &mut e,
            &mut self.ctx,
            (cat, field),
            (coded_ctx, sig_base, abs_base),
            max,
            out,
        );
        self.put_back(e);
        result
    }
}

/// The bins of a residual block of category `cat`: its `coded_block_flag` with context
/// `coded_ctx` (none for 8x8 blocks), its significance map with contexts from `sig_base`, and
/// its levels with contexts from `abs_base`.
#[inline(always)]
fn block_bins(
    e: &mut Engine<'_>,
    ctx: &mut [u8; CONTEXTS],
    (cat, field): (u8, bool),
    (coded_ctx, sig_base, abs_base): (usize, usize, usize),
    max: usize,
    out: (&mut [i32], &[u8]),
) -> Result<u8, Corrupt> {
    let mut bin = |e: &mut Engine<'_>, i: usize| ctx.get_mut(i).map_or(0, |s| e.decision(s));
    if cat != 5 && bin(e, coded_ctx) == 0 {
        return Ok(0);
    }
    let last_base = match (cat, field) {
        (5, false) => 417,
        (5, true) => 451,
        _ => sig_base + 61,
    };
    let sig_8x8 = if field { &SIG_8X8_FIELD } else { &SIG_8X8 };
    let mut positions = [0u8; 64];
    let mut count = 0;
    let mut ended = false;
    for i in 0..max.saturating_sub(1) {
        let (sig, last) = match cat {
            5 => (
                sig_base + usize::from(sig_8x8.get(i).copied().unwrap_or(0)),
                last_base + usize::from(LAST_8X8.get(i).copied().unwrap_or(0)),
            ),
            3 => (sig_base + i.min(2), last_base + i.min(2)),
            _ => (sig_base + i, last_base + i),
        };
        if bin(e, sig) == 1 {
            if let Some(p) = positions.get_mut(count) {
                *p = i as u8;
            }
            count += 1;
            if bin(e, last) == 1 {
                ended = true;
                break;
            }
        }
    }
    if !ended {
        if let Some(p) = positions.get_mut(count) {
            *p = max.saturating_sub(1) as u8;
        }
        count += 1;
    }
    levels(
        e,
        ctx,
        (cat, abs_base),
        positions.get(..count).unwrap_or_default(),
        out,
    )?;
    Ok(1)
}

/// The levels of the coefficients at `positions`, the last first (9.3.2.3 and 9.3.3.1.3), each
/// put in `out` where `scan` places it.
#[inline(always)]
fn levels(
    e: &mut Engine<'_>,
    ctx: &mut [u8; CONTEXTS],
    (cat, base): (u8, usize),
    positions: &[u8],
    (out, scan): (&mut [i32], &[u8]),
) -> Result<(), Corrupt> {
    let (mut gt1, mut eq1) = (0usize, 0usize);
    let most_gt1 = if cat == 3 { 3 } else { 4 };
    let mut bin = |e: &mut Engine<'_>, i: usize| ctx.get_mut(i).map_or(0, |s| e.decision(s));
    for &pos in positions.iter().rev() {
        let first = base + if gt1 != 0 { 0 } else { (1 + eq1).min(4) };
        let mut v = 0u32;
        if bin(e, first) == 1 {
            v = 1;
            let rest = base + 5 + gt1.min(most_gt1);
            while v < 14 && bin(e, rest) == 1 {
                v += 1;
            }
            if v == 14 {
                v += e.exp_golomb(0)?;
            }
        }
        let level = i32::try_from(v + 1).map_err(|_| Corrupt)?.min(32768);
        let level = if e.bypass() == 1 { -level } else { level };
        if let Some(c) = scan
            .get(usize::from(pos))
            .and_then(|&p| out.get_mut(usize::from(p)))
        {
            *c = level;
        }
        if v == 0 {
            eq1 += 1;
        } else {
            gt1 += 1;
        }
    }
    Ok(())
}
