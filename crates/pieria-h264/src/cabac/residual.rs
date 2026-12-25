//! `residual_block_cabac()` (ITU-T H.264, 7.3.5.3.3): a block's `coded_block_flag`, whose
//! context follows the neighbouring blocks (9.3.3.1.1.9), its significance map, and its levels
//! from the highest frequency down (9.3.3.1.3).

use super::{CONTEXTS, Cabac, Engine};
use crate::error::Corrupt;
use crate::layer::{Block, Here, Levels};
use crate::picture::{Current, Kind, Layout, block_xy};
use crate::sample::Sample;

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

impl<L: Layout> Cabac<'_, L> {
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

    /// `condTermFlagN` of a neighbour inside the macroblock, `back` places before the block at
    /// `here` in the grid `counts`: whether it was coded. Such a neighbour was decoded before
    /// the block and is no I_PCM macroblock's, so its flag in the grid is the term, with no
    /// need to find it as a block of another macroblock is found (6.4.11.4).
    fn near(counts: &[u8], here: usize, back: usize) -> bool {
        here.checked_sub(back)
            .and_then(|i| counts.get(i))
            .is_some_and(|&c| c != 0)
    }

    /// `condTermFlagN` of a neighbour in another macroblock, at `found` in the grid `counts`
    /// if it is there ([`Current::left_of`] and the like): whether it was coded, or whether
    /// this macroblock is intra where it isn't there. An I_PCM macroblock's blocks, which all
    /// count as coded, are so in the grid ([`crate::residual::all_coded`]), and a skipped
    /// macroblock's or one with no residual are not, so the grid answers for every kind.
    fn across(counts: &[u8], at: Here, found: Option<usize>) -> bool {
        match found {
            Some(i) => counts.get(i).is_some_and(|&c| c != 0),
            None => at.intra,
        }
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
                    let n = pic.neighbour::<L>(at.mb, above, at.slice);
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
                let (x, y) = at.block(usize::from(blk));
                debug_assert_eq!((x, y), block_xy(pic.mbs_x, at.mb, usize::from(blk)));
                let near = |back| Self::near(&pic.counts, y * pic.w4() + x, back);
                let terms = (
                    if x % 4 != 0 {
                        near(1)
                    } else {
                        Self::across(&pic.counts, at, pic.left_of::<L>(at, y % 4))
                    },
                    if y % 4 != 0 {
                        near(pic.w4())
                    } else {
                        Self::across(&pic.counts, at, pic.above::<L>(at, x % 4))
                    },
                );
                let term = |dx: isize, dy: isize| {
                    let found =
                        pic.block::<L>(x as isize + dx, y as isize + dy, at.mb, blk, at.slice);
                    Self::coded_term(found.map(|(n, _)| n), pic, at, |_| {
                        found
                            .and_then(|(_, i)| pic.counts.get(i))
                            .is_some_and(|&c| c != 0)
                    })
                };
                debug_assert_eq!(terms, (term(-1, 0), term(0, -1)), "luma block {blk}");
                terms
            }
            Block::ChromaAc(comp, blk) => {
                let (col, row) = (usize::from(blk % 2), usize::from(blk / 2));
                let (ux, uy) = (at.first.0 / 2 + col, at.first.1 / 2 + row);
                let grid = pic.chroma_counts.get(usize::from(comp));
                let grid = grid.map_or(&[][..], |g| g);
                let w2 = pic.mbs_x * 2;
                let near = |back| Self::near(grid, uy * w2 + ux, back);
                let terms = (
                    if col != 0 {
                        near(1)
                    } else {
                        Self::across(grid, at, pic.chroma_left_of::<L>(at, row))
                    },
                    if row != 0 {
                        near(w2)
                    } else {
                        Self::across(grid, at, pic.chroma_above::<L>(at, col))
                    },
                );
                let (x, y) = (ux as isize, uy as isize);
                let term = |nx: isize, ny: isize| {
                    let found = pic.chroma_block::<L>(nx, ny, at.mb, at.slice);
                    Self::coded_term(found.map(|(n, _)| n), pic, at, |_| {
                        found
                            .and_then(|(_, i)| grid.get(i))
                            .is_some_and(|&c| c != 0)
                    })
                };
                debug_assert_eq!(
                    terms,
                    (term(x - 1, y), term(x, y - 1)),
                    "chroma block {blk}"
                );
                terms
            }
            Block::Luma8x8(_) => (false, false),
        };
        usize::from(terms.0) + 2 * usize::from(terms.1)
    }

    /// Decodes one residual block of at most `max` coefficients into `out`. Gives its
    /// `coded_block_flag` (1 for an 8x8 block, which has none and is coded). Its bins are
    /// decoded with the engine's registers held in a local.
    pub(super) fn residual_block(
        &mut self,
        pic: &Current,
        at: Here,
        block: Block,
        out: Levels<'_, L::S>,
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
fn block_bins<S: Sample>(
    e: &mut Engine<'_>,
    ctx: &mut [u8; CONTEXTS],
    (cat, field): (u8, bool),
    (coded_ctx, sig_base, abs_base): (usize, usize, usize),
    max: usize,
    out: Levels<'_, S>,
) -> Result<u8, Corrupt> {
    if cat != 5 && ctx.get_mut(coded_ctx).map_or(0, |s| e.decision(s)) == 0 {
        return Ok(0);
    }
    let last_base = match (cat, field) {
        (5, false) => 417,
        (5, true) => 451,
        _ => sig_base + 61,
    };
    let mut positions = [0u8; 64];
    let count = {
        // The significance and last-significance contexts lie apart, the first below.
        let (below, from_last) = ctx.split_at_mut(last_base);
        let sig = below.get_mut(sig_base..).unwrap_or_default();
        if cat == 5 {
            let sig_8x8 = if field { &SIG_8X8_FIELD } else { &SIG_8X8 };
            // An 8x8 block's 9 last-significance contexts follow its 15 significance ones.
            let Some(both) = sig
                .first_chunk_mut::<15>()
                .zip(from_last.first_chunk_mut::<9>())
            else {
                return Err(Corrupt);
            };
            map_8x8(e, both, sig_8x8, &mut positions)
        } else {
            let (Some(sig), Some(last)) = (
                sig.first_chunk_mut::<15>(),
                from_last.first_chunk_mut::<15>(),
            ) else {
                return Err(Corrupt);
            };
            map(e, (sig, last), max, &mut positions)
        }
    };
    let (Some(abs), Some(positions)) = (
        ctx.get_mut(abs_base..)
            .and_then(<[u8]>::first_chunk_mut::<10>),
        positions.get(..count),
    ) else {
        return Err(Corrupt);
    };
    levels(e, abs, cat, positions, out)?;
    Ok(1)
}

/// The significance map of a block of at most `max` coefficients, 16 at most, whose `i`-th
/// significance and last-significance flags have contexts `sig[i]` and `last[i]` (categories 0
/// to 4; 4:2:0 chroma DC's 4 take `min(i, 2)`, which is `i` below 3): the coefficients' places
/// into `positions`, and how many there are.
#[inline(always)]
fn map(
    e: &mut Engine<'_>,
    (sig, last): (&mut [u8; 15], &mut [u8; 15]),
    max: usize,
    positions: &mut [u8; 64],
) -> usize {
    let mut count = 0;
    let end = max.saturating_sub(1).min(15);
    for i in 0..end {
        if sig.get_mut(i).map_or(0, |s| e.decision(s)) == 1 {
            if let Some(p) = positions.get_mut(count & 63) {
                *p = i as u8;
            }
            count += 1;
            if last.get_mut(i).map_or(0, |l| e.decision(l)) == 1 {
                return count;
            }
        }
    }
    if let Some(p) = positions.get_mut(count) {
        *p = end as u8;
    }
    count + 1
}

/// Where [`map_8x8`] keeps the last-significance contexts in its copy: after the 15
/// significance ones.
const LAST_AT: u8 = 16;

/// [`LAST_8X8`] as places in [`map_8x8`]'s copy of the contexts.
#[allow(
    clippy::indexing_slicing,
    reason = "worked out at compile time, where an index past a table stops the build"
)]
const LAST_PLACE: [u8; 63] = {
    let mut at = [0; 63];
    let mut i = 0;
    while i < 63 {
        at[i] = LAST_AT + LAST_8X8[i];
        i += 1;
    }
    at
};

/// [`map`] for an 8x8 block (category 5), whose flags' contexts go by `sig_8x8` and
/// [`LAST_8X8`] from `sig` and `last`. The 24 states are copied into 32 bytes on the stack for
/// the block's bins and copied back after: a place of five bits needs no check there, and no
/// register holds where they are.
#[inline(always)]
fn map_8x8(
    e: &mut Engine<'_>,
    (sig, last): (&mut [u8; 15], &mut [u8; 9]),
    sig_8x8: &[u8; 63],
    positions: &mut [u8; 64],
) -> usize {
    let mut states = [0u8; 32];
    if let Some((s, l)) = states.split_first_chunk_mut::<15>() {
        *s = *sig;
        if let Some(l) = l.get_mut(1..).and_then(<[u8]>::first_chunk_mut::<9>) {
            *l = *last;
        }
    }
    let mut count = 0;
    let mut ended = false;
    for (i, (&si, &li)) in sig_8x8.iter().zip(&LAST_PLACE).enumerate() {
        let state = states.get_mut(usize::from(si & 31));
        if state.map_or(0, |s| e.decision(s)) == 1 {
            if let Some(p) = positions.get_mut(count & 63) {
                *p = i as u8;
            }
            count += 1;
            let state = states.get_mut(usize::from(li & 31));
            if state.map_or(0, |l| e.decision(l)) == 1 {
                ended = true;
                break;
            }
        }
    }
    if !ended {
        if let Some(p) = positions.get_mut(count) {
            *p = 63;
        }
        count += 1;
    }
    if let Some((s, l)) = states.split_first_chunk::<15>() {
        *sig = *s;
        if let Some(l) = l.get(1..).and_then(<[u8]>::first_chunk::<9>) {
            *last = *l;
        }
    }
    count
}

/// The levels of the coefficients at `positions`, the last first (9.3.2.3 and 9.3.3.1.3), with
/// the category's level contexts `abs`, each put in `out`.
#[inline(always)]
fn levels<S: Sample>(
    e: &mut Engine<'_>,
    abs: &mut [u8; 10],
    cat: u8,
    positions: &[u8],
    mut out: Levels<'_, S>,
) -> Result<(), Corrupt> {
    let (mut gt1, mut eq1) = (0usize, 0usize);
    let most_gt1 = if cat == 3 { 3 } else { 4 };
    for &pos in positions.iter().rev() {
        let first = if gt1 != 0 { 0 } else { (1 + eq1).min(4) };
        let mut v = 0u32;
        if abs.get_mut(first).map_or(0, |s| e.decision(s)) == 1 {
            v = 1;
            // The prefix's bins after the first share a context, held in a local through them
            // so that each bin takes its state from the one before without memory between.
            if let Some(slot) = abs.get_mut(5 + gt1.min(most_gt1)) {
                let mut state = *slot;
                while v < 14 && e.decision(&mut state) == 1 {
                    v += 1;
                }
                *slot = state;
            }
            if v == 14 {
                v += e.exp_golomb(0)?;
            }
        }
        let level = i32::try_from(v + 1).map_err(|_| Corrupt)?.min(S::COEFFS);
        let level = if e.bypass() == 1 { -level } else { level };
        out.put(usize::from(pos), level);
        if v == 0 {
            eq1 += 1;
        } else {
            gt1 += 1;
        }
    }
    Ok(())
}
