//! Coding blocks against their predictions: transform, levels, and the reconstruction every
//! decoder makes from them.

use crate::intra::{Around, chroma_8x8, chroma_number, square_allowed};
use crate::mb::{CHROMA_BITS, CHROMA_DC_BITS, LUMA_DC_BIT};
use crate::pixels::{residual, satd};
use crate::quant::Quant;
use crate::tables::{BLOCK_XY, ZIGZAG_4X4, ZIGZAG_8X8, chroma_qp};
use crate::transform::{add_4x4, add_8x8, forward_4x4, forward_8x8, hadamard_2x2, hadamard_4x4};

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
    scan.map(|at| levels.get(usize::from(at)).copied().unwrap_or(0))
}

/// Codes a 4x4 block; its levels go to `out` if there are any.
pub(crate) fn code_4x4(
    source: &[[u8; 4]; 4],
    prediction: &[[u8; 4]; 4],
    quant: &Quant,
    out: &mut Vec<i16>,
) -> Option<[[u8; 4]; 4]> {
    let levels = quant.levels_4x4(&forward_4x4(&residual(source, prediction)));
    if levels == [0; 16] {
        return None;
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
    let levels = quant.levels_8x8(&forward_8x8(&residual(source, prediction)));
    if levels == [0; 64] {
        return None;
    }
    out.extend_from_slice(&scanned(&levels, &ZIGZAG_8X8));
    Some(add_8x8(&quant.scaled_8x8(&levels), prediction))
}

/// The `N`-square block at (`x`, `y`) of `from`.
#[inline(always)]
pub(crate) fn part<const N: usize, const W: usize, const H: usize>(
    from: &[[u8; W]; H],
    (x, y): (usize, usize),
) -> [[u8; N]; N] {
    let mut out = [[0; N]; N];
    for (out, line) in out.iter_mut().zip(from.get(y..).unwrap_or_default()) {
        if let Some(s) = line.get(x..).and_then(<[u8]>::first_chunk::<N>) {
            *out = *s;
        }
    }
    out
}

/// Puts `block` at (`x`, `y`) of `into`.
#[inline(always)]
pub(crate) fn place<const N: usize, const W: usize, const H: usize>(
    into: &mut [[u8; W]; H],
    (x, y): (usize, usize),
    block: &[[u8; N]; N],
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
/// reconstruction.
pub(crate) fn code_inter(
    source: &[[u8; 16]; 16],
    picture: &mut [[u8; 16]; 16],
    eight: bool,
    quant: &Quant,
    out: &mut Vec<i16>,
) -> Pattern {
    let mut pattern = Pattern::default();
    for (b8, blocks) in BLOCK_XY.as_chunks::<4>().0.iter().enumerate() {
        if eight {
            let at = (b8 % 2 * 8, b8 / 2 * 8);
            let coded = code_8x8(&part(source, at), &part(picture, at), quant, out);
            if let Some(block) = coded {
                place(picture, at, &block);
                pattern.cbp |= 1 << b8;
                pattern.nonzero |= bits_8x8(b8);
            }
            continue;
        }
        for &(x, y) in blocks {
            let at = (4 * x, 4 * y);
            let coded = code_4x4(&part(source, at), &part(picture, at), quant, out);
            if let Some(block) = coded {
                place(picture, at, &block);
                pattern.cbp |= 1 << b8;
                pattern.nonzero |= 1 << (4 * y + x);
            }
        }
    }
    pattern
}

/// Codes an Intra_16x16 macroblock's luma over `picture`, its prediction, which becomes its
/// reconstruction (8.5.2).
pub(crate) fn code_16x16(
    source: &[[u8; 16]; 16],
    picture: &mut [[u8; 16]; 16],
    quant: &Quant,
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
        *levels = without_dc(quant.levels_4x4(&w));
        if *levels != [0; 16] {
            pattern.nonzero |= 1 << i;
            pattern.cbp = 15;
        }
    }
    let dc = quant.levels_luma_dc(&hadamard_4x4(&dc));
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
    let dc = quant.scaled_luma_dc(&hadamard_4x4(&dc.map(i32::from)));
    for (i, (levels, dc)) in levels.iter().zip(dc).enumerate() {
        let at = (4 * (i % 4), 4 * (i / 4));
        add_with_dc(picture, at, quant.scaled_4x4(levels), dc);
    }
    pattern
}

/// `levels` with the DC term's 0.
fn without_dc(mut levels: [i16; 16]) -> [i16; 16] {
    let [dc, ..] = &mut levels;
    *dc = 0;
    levels
}

/// Adds the block of scaled coefficients `d`, `dc` in place of its first, at `at` of `picture`.
fn add_with_dc<const N: usize>(
    picture: &mut [[u8; N]; N],
    at: (usize, usize),
    mut d: [i32; 16],
    dc: i32,
) {
    let [first, ..] = &mut d;
    *first = dc;
    if d != [0; 16] {
        let block = add_4x4(&d, &part(picture, at));
        place(picture, at, &block);
    }
}

/// Codes both chroma components of a macroblock at luma QP `qp` over `picture`, their
/// predictions, which become their reconstructions (8.5.4).
pub(crate) fn code_chroma(
    source: &[[[u8; 8]; 8]; 2],
    picture: &mut [[[u8; 8]; 8]; 2],
    (qp, intra): (u8, bool),
    out: &mut Vec<i16>,
) -> Pattern {
    let quant = Quant::new(chroma_qp(qp), intra);
    let mut pattern = Pattern::default();
    let mut levels = [[[0; 16]; 4]; 2];
    let mut scaled_dc = [[0; 4]; 2];
    for (c, (source, picture)) in source.iter().zip(picture.iter()).enumerate() {
        let mut dc = [0; 4];
        let blocks = levels.iter_mut().skip(c).take(1).flatten();
        for (i, (levels, dc)) in blocks.zip(&mut dc).enumerate() {
            let at = (4 * (i % 2), 4 * (i / 2));
            let w = forward_4x4(&residual::<4, 4>(&part(source, at), &part(picture, at)));
            *dc = w.first().map_or(0, |&v| i32::from(v));
            *levels = without_dc(quant.levels_4x4(&w));
            if *levels != [0; 16] {
                pattern.nonzero |= 1 << (CHROMA_BITS as usize + 4 * c + i);
                pattern.cbp = 2 << 4;
            }
        }
        let dc = quant.levels_chroma_dc(hadamard_2x2(dc));
        if dc != [0; 4] {
            pattern.nonzero |= 1 << (CHROMA_DC_BITS as usize + c);
            pattern.cbp = pattern.cbp.max(1 << 4);
            out.extend_from_slice(&dc);
        }
        if let Some(scaled) = scaled_dc.get_mut(c) {
            *scaled = quant.scaled_chroma_dc(hadamard_2x2(dc.map(i32::from)));
        }
    }
    if pattern.cbp == 0 {
        return pattern;
    }
    for ((levels, dc), picture) in levels.iter().zip(scaled_dc).zip(picture) {
        for (i, (levels, dc)) in levels.iter().zip(dc).enumerate() {
            if *levels != [0; 16] {
                out.extend_from_slice(&scanned(levels, &ZIGZAG_4X4));
            }
            let at = (4 * (i % 2), 4 * (i / 2));
            add_with_dc(picture, at, quant.scaled_4x4(levels), dc);
        }
    }
    pattern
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
