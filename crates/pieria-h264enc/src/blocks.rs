//! Coding blocks against their predictions: transform, levels, and the reconstruction every
//! decoder makes from them.

use crate::cost::Lambda;
use crate::intra::{Around, chroma_8x8, chroma_number, square_allowed};
use crate::mb::{CHROMA_BITS, CHROMA_DC_BITS, LUMA_DC_BIT};
use crate::pixels::{residual, satd, squares};
use crate::quant::Quant;
use crate::simd;
use crate::tables::{BLOCK_XY, ZIGZAG_4X4, ZIGZAG_8X8, chroma_qp};
use crate::transform::{add_4x4, forward_4x4, forward_8x8, hadamard_2x2, hadamard_4x4};

/// What coding a macroblock's luma or chroma gave: its part of `coded_block_pattern` and of
/// [`crate::mb::Mb::nonzero`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Pattern {
    pub(crate) cbp: u8,
    pub(crate) nonzero: u32,
}

/// A block's levels in the order of `scan`.
#[inline(always)]
fn scanned<const N: usize>(levels: &[i16; N], scan: &[u8; N]) -> [i16; N] {
    // Every place is under `N`, a power of two: said so, none has to be checked.
    scan.map(|at| levels.get(usize::from(at) % N).copied().unwrap_or(0))
}

/// Whether a block has no levels. Without a branch at each, it is done in a few instructions.
#[inline(always)]
fn none<const N: usize>(levels: &[i16; N]) -> bool {
    levels.iter().fold(0, |any, level| any | level) == 0
}

/// Codes a 4x4 block; its levels go to `out` if there are any.
pub(crate) fn code_4x4(
    source: &[[u8; 4]; 4],
    prediction: &[[u8; 4]; 4],
    quant: &Quant,
    out: &mut Vec<i16>,
) -> Option<[[u8; 4]; 4]> {
    let mut levels = quant.levels_4x4(&forward_4x4(&residual(source, prediction)));
    if none(&levels) {
        return None;
    }
    if quant.wide() {
        levels = quant.narrowed_4x4(levels, None);
        if none(&levels) {
            return None;
        }
    }
    out.extend_from_slice(&scanned(&levels, &ZIGZAG_4X4));
    Some(add_4x4(&quant.scaled_4x4(&levels), prediction))
}

/// Codes an 8x8 block with the 8x8 transform; its levels go to `out` if there are any.
pub(crate) fn code_8x8(
    source: &[[u8; 8]; 8],
    prediction: &[[u8; 8]; 8],
    quant: &Quant,
    out: &mut Vec<i16>,
) -> Option<[[u8; 8]; 8]> {
    let mut levels = quant.levels_8x8(&forward_8x8(&residual(source, prediction)));
    if none(&levels) {
        return None;
    }
    if quant.wide() {
        levels = quant.narrowed_8x8(levels);
        if none(&levels) {
            return None;
        }
    }
    out.extend_from_slice(&scanned(&levels, &ZIGZAG_8X8));
    let scaled = quant.scaled_8x8(&levels);
    Some(simd::add_8x8(simd::level(), &scaled, prediction))
}

/// The `N` × `M` block at (`x`, `y`) of `from`.
#[inline(always)]
pub(crate) fn part<const N: usize, const M: usize, const W: usize, const H: usize>(
    from: &[[u8; W]; H],
    (x, y): (usize, usize),
) -> [[u8; N]; M] {
    let mut out = [[0; N]; M];
    for (out, line) in out.iter_mut().zip(from.get(y..).unwrap_or_default()) {
        if let Some(s) = line.get(x..).and_then(<[u8]>::first_chunk::<N>) {
            *out = *s;
        }
    }
    out
}

/// Puts `block` at (`x`, `y`) of `into`.
#[inline(always)]
pub(crate) fn place<const N: usize, const M: usize, const W: usize, const H: usize>(
    into: &mut [[u8; W]; H],
    (x, y): (usize, usize),
    block: &[[u8; N]; M],
) {
    let lines = into.get_mut(y..).unwrap_or_default();
    for (line, row) in lines.iter_mut().zip(block) {
        if let Some(s) = line.get_mut(x..).and_then(<[u8]>::first_chunk_mut::<N>) {
            *s = *row;
        }
    }
}

/// The [`Pattern::nonzero`] bits of 8x8 luma block `b8`.
pub(crate) fn bits_8x8(b8: usize) -> u32 {
    0x33 << (2 * (b8 % 2) + 8 * (b8 / 2))
}

/// Codes an inter macroblock's luma over `picture`, its prediction, which becomes its
/// reconstruction. An 8x8 block whose levels cost more bits than they mend at `lambda` goes
/// without.
pub(crate) fn code_inter(
    source: &[[u8; 16]; 16],
    picture: &mut [[u8; 16]; 16],
    eight: bool,
    (quant, lambda): (&Quant, Lambda),
    out: &mut Vec<i16>,
) -> Pattern {
    let mut pattern = Pattern::default();
    for (b8, blocks) in BLOCK_XY.as_chunks::<4>().0.iter().enumerate() {
        let at = (b8 % 2 * 8, b8 / 2 * 8);
        let (wanted, before): ([[u8; 8]; 8], _) = (part(source, at), part(picture, at));
        let without = squares(&wanted, &before);
        if without <= lambda.of_squares(LEAST_BITS) {
            continue;
        }
        let (start, mut nonzero, mut coded) = (out.len(), 0, before);
        if eight {
            if let Some(block) = code_8x8(&wanted, &before, quant, out) {
                (coded, nonzero) = (block, bits_8x8(b8));
            }
        } else {
            for (i, &(x, y)) in blocks.iter().enumerate() {
                let at = (i % 2 * 4, i / 2 * 4);
                let block = code_4x4(&part(&wanted, at), &part(&before, at), quant, out);
                if let Some(block) = block {
                    place(&mut coded, at, &block);
                    nonzero |= 1 << (4 * y + x);
                }
            }
        }
        if nonzero == 0 {
            continue;
        }
        let bits = level_bits(
            out.get(start..).unwrap_or_default(),
            if eight { 64 } else { 16 },
        );
        if without <= squares(&wanted, &coded).saturating_add(lambda.of_squares(bits)) {
            out.truncate(start);
            continue;
        }
        place(picture, at, &coded);
        pattern.cbp |= 1 << b8;
        pattern.nonzero |= nonzero;
    }
    pattern
}

/// The least [`level_bits`] gives where there is a level: a prediction off by no more than these
/// cost can't be mended for less, which most are, and needs no transform.
const LEAST_BITS: u32 = 8;

/// About how many bits the levels of blocks of `size`, in scan order, take, with what says that
/// there are any.
pub(crate) fn level_bits(levels: &[i16], size: usize) -> u32 {
    let (bits, _) = tally::<false>(levels, size, 0);
    bits
}

/// [`level_bits`] of blocks of 16, and how many bins they take, the first `long` levels being
/// those of 8x8 blocks (9.3.2.3 and 9.3.3.1.3).
pub(crate) fn level_bits_and_bins(levels: &[i16], long: usize) -> (u32, u32) {
    tally::<true>(levels, 16, long)
}

/// Where the last level of `block` is that isn't 0. Most blocks end in many zeros, those of 64
/// levels above all, so it looks at them eight at a time before one by one.
#[inline(always)]
pub(crate) fn last_level(block: &[i16]) -> Option<usize> {
    let within = |levels: &[i16]| levels.iter().rposition(|&l| l != 0);
    let (eights, rest) = block.as_chunks::<8>();
    if let Some(at) = within(rest) {
        return Some(8 * eights.len() + at);
    }
    let any = |eight: &[i16; 8]| eight.iter().fold(0, |any, level| any | level) != 0;
    let eight = eights.iter().rposition(any)?;
    within(eights.get(eight)?).map(|at| 8 * eight + at)
}

/// The bits of `levels`, and if `BINS` says so their bins.
#[inline(always)]
fn tally<const BINS: bool>(levels: &[i16], size: usize, long: usize) -> (u32, u32) {
    // In halves of a bit: a zero before the last level takes one, a level its place, size and
    // sign. Set by BD-rate over the benchmark's clips, chroma counted.
    let mut bits = 8;
    // The bins, and the places since the last level of an 8x8 block.
    let (mut bins, mut empty) = (0, 0);
    for (at, block) in levels.chunks(size).enumerate() {
        let eight = 16 * at < long;
        if BINS && !(eight && at % 4 > 0) {
            empty = 0;
        }
        let count = block.iter().map(|&l| u16::from(l != 0)).sum::<u16>();
        let Some(last) = last_level(block) else {
            empty += 16;
            continue;
        };
        bits += last as u32 + 1 + 7 * u32::from(count);
        // Most blocks' levels are all of size 1, which adds nothing.
        let all = block.iter().fold(0, |all, l| all | l.unsigned_abs());
        if all > 1 {
            let sizes = block.iter().take(last + 1).map(|l| l.unsigned_abs() | 1);
            bits += 4 * sizes.map(u16::ilog2).sum::<u32>();
        }
        if BINS {
            // Whether each place up to the last has a level, which the block's last place needn't
            // say of itself nor that it is the last; and of a 4x4 block whether it has any.
            let said = last as u32 + if eight { 1 } else { 2 };
            let end = last == 15 && !(eight && at % 4 < 3);
            bins += empty + said - if end { 2 } else { 0 };
            empty = 15 - last as u32;
            // A level's size and sign, and whether it is the last.
            let sizes = block.iter().map(|l| u32::from(l.unsigned_abs()));
            bins += 2 * u32::from(count);
            bins += if all < 15 {
                sizes.sum::<u32>()
            } else {
                // Past 14 it is one, and two for each doubling.
                let long = |size: u32| size.min(15) + 2 * size.saturating_sub(14).max(1).ilog2();
                sizes.map(long).sum::<u32>()
            };
        }
    }
    (bits / 2, bins)
}

/// Codes an Intra_16x16 macroblock's luma over `picture`, its prediction, which becomes its
/// reconstruction (8.5.2): the blocks' means alone if not `all`.
pub(crate) fn code_16x16(
    source: &[[u8; 16]; 16],
    picture: &mut [[u8; 16]; 16],
    (quant, all): (&Quant, bool),
    out: &mut Vec<i16>,
) -> Pattern {
    // Each block's levels and its DC term, by raster place.
    let mut levels = [[0; 16]; 16];
    let mut dc = [0; 16];
    let mut pattern = Pattern::default();
    for (i, (levels, dc)) in levels.iter_mut().zip(&mut dc).enumerate() {
        let at = (4 * (i % 4), 4 * (i / 4));
        let w = forward_4x4(&residual::<4, 4>(&part(source, at), &part(picture, at)));
        *dc = w.first().map_or(0, |&v| i32::from(v));
        if all {
            *levels = without_dc(quant.levels_4x4(&w));
        }
    }
    let dc = quant.levels_luma_dc(&hadamard_4x4(&dc));
    let means = quant.scaled_luma_dc(&hadamard_4x4(&dc.map(i32::from)));
    for (i, (levels, &mean)) in levels.iter_mut().zip(&means).enumerate() {
        if quant.wide() {
            *levels = quant.narrowed_4x4(*levels, Some(mean));
        }
        if !none(levels) {
            pattern.nonzero |= 1 << i;
            pattern.cbp = 15;
        }
    }
    if dc != [0; 16] {
        pattern.nonzero |= 1 << LUMA_DC_BIT;
        out.extend_from_slice(&scanned(&dc, &ZIGZAG_4X4));
    }
    for (x, y) in BLOCK_XY {
        let i = 4 * y + x;
        if let Some(levels) = levels.get(i).filter(|_| pattern.nonzero >> i & 1 == 1) {
            out.extend_from_slice(&scanned(levels, &ZIGZAG_4X4));
        }
    }
    for (i, (levels, mean)) in levels.iter().zip(means).enumerate() {
        let at = (4 * (i % 4), 4 * (i / 4));
        add_with_dc(picture, at, (quant, levels), mean);
    }
    pattern
}

/// `levels` with the DC term's 0.
fn without_dc(mut levels: [i16; 16]) -> [i16; 16] {
    let [dc, ..] = &mut levels;
    *dc = 0;
    levels
}

/// Adds the block of `levels`, with the scaled DC term `dc` in place of its first, at `at` of
/// `picture`.
fn add_with_dc<const N: usize>(
    picture: &mut [[u8; N]; N],
    at: (usize, usize),
    (quant, levels): (&Quant, &[i16; 16]),
    dc: i32,
) {
    if !none(levels) {
        let mut d = quant.scaled_4x4(levels);
        let [first, ..] = &mut d;
        *first = dc;
        let block = add_4x4(&d, &part(picture, at));
        place(picture, at, &block);
    } else if dc != 0 {
        // The transform of a mean alone is the same everywhere (8.5.12.2).
        let by = (dc + 32) >> 6;
        let before: [[u8; 4]; 4] = part(picture, at);
        let block = before.map(|row| row.map(|s| (i32::from(s) + by).clamp(0, 255) as u8));
        place(picture, at, &block);
    }
}

/// Chroma's levels, transformed and quantised.
struct Chroma {
    quant: Quant,
    /// By component, the DC terms, and each block's others.
    dc: [[i16; 4]; 2],
    ac: [[[i16; 16]; 4]; 2],
}

impl Chroma {
    fn new(source: &[[[u8; 8]; 8]; 2], picture: &[[[u8; 8]; 8]; 2], quant: Quant) -> Self {
        let mut out = Self {
            quant,
            dc: [[0; 4]; 2],
            ac: [[[0; 16]; 4]; 2],
        };
        let into = out.dc.iter_mut().zip(&mut out.ac);
        for ((dc, ac), (source, picture)) in into.zip(source.iter().zip(picture)) {
            let mut means = [0; 4];
            for (i, (levels, mean)) in ac.iter_mut().zip(&mut means).enumerate() {
                let at = (4 * (i % 2), 4 * (i / 2));
                let w = forward_4x4(&residual::<4, 4>(&part(source, at), &part(picture, at)));
                *mean = w.first().map_or(0, |&v| i32::from(v));
                *levels = without_dc(quant.levels_4x4(&w));
            }
            *dc = quant.levels_chroma_dc(hadamard_2x2(means));
        }
        out
    }

    /// Puts its levels out in the order coded (7.3.5.3), and says which there are.
    fn put(&self, out: &mut Vec<i16>) -> Pattern {
        let mut pattern = Pattern::default();
        for (c, dc) in self.dc.iter().enumerate().filter(|(_, dc)| **dc != [0; 4]) {
            pattern.nonzero |= 1 << (CHROMA_DC_BITS as usize + c);
            pattern.cbp = 1 << 4;
            out.extend_from_slice(dc);
        }
        for (i, levels) in self.ac.iter().flatten().enumerate() {
            if !none(levels) {
                pattern.nonzero |= 1 << (CHROMA_BITS as usize + i);
                pattern.cbp = 2 << 4;
                out.extend_from_slice(&scanned(levels, &ZIGZAG_4X4));
            }
        }
        pattern
    }

    /// Reconstructs over `picture`, the prediction.
    fn add(&self, picture: &mut [[[u8; 8]; 8]; 2]) {
        for ((dc, ac), picture) in self.dc.iter().zip(&self.ac).zip(picture) {
            let dc = self.quant.scaled_chroma_dc(hadamard_2x2(dc.map(i32::from)));
            for (i, (levels, dc)) in ac.iter().zip(dc).enumerate() {
                let at = (4 * (i % 2), 4 * (i / 2));
                add_with_dc(picture, at, (&self.quant, levels), dc);
            }
        }
    }
}

/// Codes both chroma components of an intra macroblock at luma QP `qp` over `picture`, their
/// predictions, which become their reconstructions (8.5.4).
pub(crate) fn code_chroma(
    source: &[[[u8; 8]; 8]; 2],
    picture: &mut [[[u8; 8]; 8]; 2],
    qp: u8,
    out: &mut Vec<i16>,
) -> Pattern {
    let chroma = Chroma::new(source, picture, Quant::new(chroma_qp(qp), true));
    let pattern = chroma.put(out);
    if pattern.cbp != 0 {
        chroma.add(picture);
    }
    pattern
}

/// The same for an inter macroblock, or one that must be thrifty, whose levels must mend what
/// their bits cost at `lambda`, those of other than DC terms by themselves too.
pub(crate) fn code_inter_chroma(
    source: &[[[u8; 8]; 8]; 2],
    picture: &mut [[[u8; 8]; 8]; 2],
    (qp, lambda): (u8, Lambda),
    out: &mut Vec<i16>,
) -> Pattern {
    let error = |picture: &[[[u8; 8]; 8]; 2]| {
        let both = source.iter().zip(picture);
        both.map(|(a, b)| squares(a, b)).sum::<u32>()
    };
    let none = error(picture);
    if none <= lambda.of_squares(LEAST_BITS) {
        return Pattern::default();
    }
    let mut chroma = Chroma::new(source, picture, Quant::new(chroma_qp(qp), false));
    let start = out.len();
    let mut best = (Pattern::default(), *picture, none);
    loop {
        let from = out.len();
        let pattern = chroma.put(out);
        if pattern.cbp == 0 {
            break;
        }
        let mut coded = *picture;
        chroma.add(&mut coded);
        let bits = level_bits(out.get(from..).unwrap_or_default(), 16);
        let cost = error(&coded).saturating_add(lambda.of_squares(bits));
        if cost < best.2 {
            best = (pattern, coded, cost);
            out.drain(start..from);
        } else {
            out.truncate(from);
        }
        if pattern.cbp == 1 << 4 {
            break;
        }
        chroma.ac = [[[0; 16]; 4]; 2];
    }
    if best.0.cbp == 0 {
        out.truncate(start);
    }
    *picture = best.1;
    best.0
}

/// The best intra prediction of both chroma components by their transformed differences:
/// `intra_chroma_pred_mode` and the samples.
pub(crate) fn predict_chroma(
    source: &[[[u8; 8]; 8]; 2],
    around: &[Around<8, 8>; 2],
) -> (u8, [[[u8; 8]; 8]; 2]) {
    let ([u, v], [su, sv]) = (around, source);
    let mut best = (u32::MAX, 0, [[[0; 8]; 8]; 2]);
    // DC first, which costs the fewest bits, so that it wins where others are no better.
    for mode in [2, 1, 0, 3] {
        if square_allowed(mode, u.edges) {
            let predicted = [chroma_8x8(u, mode), chroma_8x8(v, mode)];
            let [pu, pv] = &predicted;
            let cost = satd(su, pu) + satd(sv, pv);
            if cost < best.0 {
                best = (cost, chroma_number(mode), predicted);
            }
        }
    }
    (best.1, best.2)
}

/// No fewer bits than `levels` take, near enough, whatever state CABAC's contexts are in when
/// their statistics are the picture's: for telling where I_PCM must be used.
pub(crate) fn most_bits(levels: &[i16]) -> usize {
    let each = |&l: &i16| match l.unsigned_abs() {
        0 => 1,
        // Significance, last, sign and a prefix that adapts to about a bit a doubling; past
        // 14 the suffix's bins are as many bits.
        l @ 1..15 => 3 + 2 * (16 - l.leading_zeros() as usize),
        l => 10 + 2 * (16 - (l - 14).leading_zeros() as usize),
    };
    levels.iter().map(each).sum()
}

#[cfg(test)]
mod tests;
