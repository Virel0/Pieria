//! A macroblock's residual (ITU-T H.264, 7.3.5.3): which blocks the coded block pattern says are
//! there, read through [`Entropy`] in the order the syntax gives them, and put in raster order
//! in [`Coeffs`]. Each block's count (CAVLC) or flag (CABAC) goes into the picture's grid for
//! the blocks after it.

use crate::error::Corrupt;
use crate::layer::{Block, Entropy, Here};
use crate::picture::{Current, block_xy};
use crate::recon::Coeffs;
use crate::tables::{
    CODED_ORDER, FIELD_4X4, FIELD_8X8, FIELD_8X8_PARTS, ZIGZAG_4X4, ZIGZAG_8X8, ZIGZAG_8X8_PARTS,
};

/// The scans of a macroblock's blocks: 4x4, 8x8, and 8x8 as CAVLC's four parts.
struct Scans {
    s4: &'static [u8; 16],
    s8: &'static [u8; 64],
    parts: &'static [[u8; 16]; 4],
}

/// The zig-zag scans for frame macroblocks, or the field scans for field macroblocks (8.5.6,
/// 8.5.7).
fn scans(field: bool) -> Scans {
    if field {
        Scans {
            s4: &FIELD_4X4,
            s8: &FIELD_8X8,
            parts: &FIELD_8X8_PARTS,
        }
    } else {
        Scans {
            s4: &ZIGZAG_4X4,
            s8: &ZIGZAG_8X8,
            parts: &ZIGZAG_8X8_PARTS,
        }
    }
}

/// Sets the count of luma 4x4 block `blk` of macroblock `mb`.
fn set_count(pic: &mut Current, mb: usize, blk: usize, n: u8) {
    let (x, y) = block_xy(pic.mbs_x, mb, blk);
    let i = y * pic.w4() + x;
    if let Some(c) = pic.counts.get_mut(i) {
        *c = n;
    }
}

/// Sets the count of chroma 4x4 block `blk` of component `comp` of macroblock `mb`.
pub(crate) fn set_chroma_count(pic: &mut Current, mb: usize, comp: usize, blk: usize, n: u8) {
    let w2 = pic.mbs_x * 2;
    let x = (mb % pic.mbs_x) * 2 + blk % 2;
    let y = (mb / pic.mbs_x) * 2 + blk / 2;
    if let Some(c) = pic
        .chroma_counts
        .get_mut(comp)
        .and_then(|g| g.get_mut(y * w2 + x))
    {
        *c = n;
    }
}

/// Gives every block of macroblock `mb` the count `n`.
fn fill(pic: &mut Current, mb: usize, n: u8) {
    for blk in 0..16 {
        set_count(pic, mb, blk, n);
    }
    for comp in 0..2 {
        for blk in 0..4 {
            set_chroma_count(pic, mb, comp, blk, n);
        }
    }
}

/// A macroblock with no residual: every count 0.
pub(crate) fn none(pic: &mut Current, mb: usize) {
    fill(pic, mb, 0);
}

/// An I_PCM macroblock: every block counts as holding 16 coefficients (9.2.1) and coded
/// (9.3.3.1.1.9).
pub(crate) fn all_coded(pic: &mut Current, mb: usize) {
    fill(pic, mb, 16);
}

/// Reads the residual of macroblock `at.mb`, whose coded block pattern is `cbp`, which is
/// Intra_16x16 if `i16` and uses 8x8 transforms if `t8`, into `c`, whose blocks are all zero.
pub(crate) fn read<E: Entropy>(
    e: &mut E,
    pic: &mut Current,
    at: Here,
    (cbp, i16, t8): (u8, bool, bool),
    c: &mut Coeffs,
) -> Result<(), Corrupt> {
    // Only nonzero levels are written, so levels a block left behind would be read as this
    // macroblock's.
    debug_assert!(c.is_clear(), "coefficients left from an earlier macroblock");
    let mb = at.mb;
    let scan = scans(pic.mb(mb).field);
    if i16 {
        let n = e.residual(pic, at, Block::LumaDc, (&mut c.dc, scan.s4), 16)?;
        c.dc_coded = n > 0;
    }
    let ac = scan.s4.get(1..).unwrap_or_default();
    for b8 in 0..4u8 {
        if cbp & (1 << b8) == 0 {
            for b4 in 0..4 {
                set_count(pic, mb, usize::from(b8 * 4 + b4), 0);
            }
            continue;
        }
        if t8 {
            luma_8x8(e, pic, at, (b8, &scan), c)?;
            continue;
        }
        for b4 in 0..4 {
            let blk = b8 * 4 + b4;
            let (block, scan, max) = if i16 {
                (Block::LumaAc(blk), ac, 15)
            } else {
                (Block::Luma4x4(blk), &scan.s4[..], 16)
            };
            let Some(out) = c.luma.get_mut(usize::from(blk)) else {
                return Err(Corrupt);
            };
            let n = e.residual(pic, at, block, (out, scan), max)?;
            set_count(pic, mb, usize::from(blk), n);
            if n > 0 {
                c.coded |= 1 << blk;
            }
        }
    }
    chroma(e, pic, at, (cbp >> 4, scan.s4), c)
}

/// An 8x8 luma block: one block of 64 with CABAC, four interleaved blocks of 16 with CAVLC
/// (7.3.5.3.2's `lumaLevel8x8[4 * i + i4x4]`).
fn luma_8x8<E: Entropy>(
    e: &mut E,
    pic: &mut Current,
    at: Here,
    (b8, scan): (u8, &Scans),
    c: &mut Coeffs,
) -> Result<(), Corrupt> {
    let Some(out) = c.luma8.get_mut(usize::from(b8)) else {
        return Err(Corrupt);
    };
    let mut any = false;
    if e.cabac() {
        let n = e.residual(pic, at, Block::Luma8x8(b8), (out, scan.s8), 64)?;
        any = n > 0;
        for b4 in 0..4 {
            set_count(pic, at.mb, usize::from(b8 * 4 + b4), n);
        }
    } else {
        for (b4, scan) in (0..4u8).zip(scan.parts) {
            let n = e.residual(pic, at, Block::Luma4x4(b8 * 4 + b4), (out, scan), 16)?;
            set_count(pic, at.mb, usize::from(b8 * 4 + b4), n);
            any |= n > 0;
        }
    }
    if any {
        c.coded |= 0xF << (4 * b8);
    }
    Ok(())
}

/// The chroma residual: both DC blocks if `cbp` (`CodedBlockPatternChroma`) is 1 or 2, then
/// the AC blocks of Cb and of Cr if it is 2.
fn chroma<E: Entropy>(
    e: &mut E,
    pic: &mut Current,
    at: Here,
    (cbp, s4): (u8, &[u8; 16]),
    c: &mut Coeffs,
) -> Result<(), Corrupt> {
    if cbp == 0 {
        for comp in 0..2 {
            for blk in 0..4 {
                set_chroma_count(pic, at.mb, comp, blk, 0);
            }
        }
        return Ok(());
    }
    for (comp, dc) in (0..2u8).zip(c.chroma_dc.iter_mut()) {
        let n = e.residual(pic, at, Block::ChromaDc(comp), (dc, &CODED_ORDER), 4)?;
        if n > 0 {
            c.chroma_dc_coded |= 1 << comp;
        }
    }
    let ac = s4.get(1..).unwrap_or_default();
    for (comp, blocks) in (0..2u8).zip(c.chroma.iter_mut()) {
        for (blk, out) in (0..4u8).zip(blocks.iter_mut()) {
            if cbp != 2 {
                set_chroma_count(pic, at.mb, usize::from(comp), usize::from(blk), 0);
                continue;
            }
            let n = e.residual(pic, at, Block::ChromaAc(comp, blk), (out, ac), 15)?;
            set_chroma_count(pic, at.mb, usize::from(comp), usize::from(blk), n);
            if n > 0
                && let Some(coded) = c.chroma_coded.get_mut(usize::from(comp))
            {
                *coded |= 1 << blk;
            }
        }
    }
    Ok(())
}
