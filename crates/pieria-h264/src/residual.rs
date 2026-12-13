//! A macroblock's residual (ITU-T H.264, 7.3.5.3): which blocks the coded block pattern says are
//! there, read through [`Entropy`] in the order the syntax gives them, and put in raster order
//! in [`Coeffs`]. Each block's count (CAVLC) or flag (CABAC) goes into the picture's grid for
//! the blocks after it.

use crate::error::Corrupt;
use crate::layer::{Block, Entropy, Here};
use crate::picture::{Current, block_xy};
use crate::recon::Coeffs;
use crate::tables::{ZIGZAG_4X4, ZIGZAG_8X8};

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
/// Intra_16x16 if `i16` and uses 8x8 transforms if `t8`, into `c`.
pub(crate) fn read<E: Entropy>(
    e: &mut E,
    pic: &mut Current,
    at: Here,
    (cbp, i16, t8): (u8, bool, bool),
    c: &mut Coeffs,
) -> Result<(), Corrupt> {
    let mb = at.mb;
    let mut list = [0i32; 64];
    if i16 {
        list.fill(0);
        let n = e.residual(pic, at, Block::LumaDc, &mut list, 16)?;
        if n > 0 {
            c.dc_coded = true;
            for (&v, &pos) in list.iter().zip(&ZIGZAG_4X4) {
                if let Some(d) = c.dc.get_mut(usize::from(pos)) {
                    *d = v;
                }
            }
        }
    }
    for b8 in 0..4u8 {
        if cbp & (1 << b8) == 0 {
            for b4 in 0..4 {
                set_count(pic, mb, usize::from(b8 * 4 + b4), 0);
            }
            continue;
        }
        if t8 {
            luma_8x8(e, pic, at, b8, c, &mut list)?;
            continue;
        }
        for b4 in 0..4 {
            let blk = b8 * 4 + b4;
            list.fill(0);
            let (block, max, start) = if i16 {
                (Block::LumaAc(blk), 15, 1)
            } else {
                (Block::Luma4x4(blk), 16, 0)
            };
            let n = e.residual(pic, at, block, &mut list, max)?;
            set_count(pic, mb, usize::from(blk), n);
            if n == 0 {
                continue;
            }
            c.coded |= 1 << blk;
            if let Some(out) = c.luma.get_mut(usize::from(blk)) {
                place(&list, out, &ZIGZAG_4X4, start);
            }
        }
    }
    chroma(e, pic, at, cbp >> 4, c, &mut list)
}

/// Puts `list`, in coded order, into `out` by `scan`, from scan position `start`.
fn place<const N: usize>(list: &[i32], out: &mut [i32; N], scan: &[u8], start: usize) {
    for (&v, &pos) in list.iter().zip(scan.iter().skip(start)) {
        if v != 0
            && let Some(o) = out.get_mut(usize::from(pos))
        {
            *o = v;
        }
    }
}

/// An 8x8 luma block: one block of 64 with CABAC, four interleaved blocks of 16 with CAVLC
/// (7.3.5.3.2's `lumaLevel8x8[4 * i + i4x4]`).
fn luma_8x8<E: Entropy>(
    e: &mut E,
    pic: &mut Current,
    at: Here,
    b8: u8,
    c: &mut Coeffs,
    list: &mut [i32; 64],
) -> Result<(), Corrupt> {
    let Some(out) = c.luma8.get_mut(usize::from(b8)) else {
        return Err(Corrupt);
    };
    let mut any = false;
    if e.cabac() {
        list.fill(0);
        let n = e.residual(pic, at, Block::Luma8x8(b8), list, 64)?;
        any = n > 0;
        place(list, out, &ZIGZAG_8X8, 0);
        for b4 in 0..4 {
            set_count(pic, at.mb, usize::from(b8 * 4 + b4), n);
        }
    } else {
        for b4 in 0..4u8 {
            let mut part = [0i32; 16];
            let n = e.residual(pic, at, Block::Luma4x4(b8 * 4 + b4), &mut part, 16)?;
            set_count(pic, at.mb, usize::from(b8 * 4 + b4), n);
            any |= n > 0;
            for (i, &v) in part.iter().enumerate() {
                let pos = ZIGZAG_8X8
                    .get(4 * i + usize::from(b4))
                    .copied()
                    .unwrap_or(0);
                if let Some(o) = out.get_mut(usize::from(pos)) {
                    *o = v;
                }
            }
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
    cbp: u8,
    c: &mut Coeffs,
    list: &mut [i32; 64],
) -> Result<(), Corrupt> {
    if cbp == 0 {
        for comp in 0..2 {
            for blk in 0..4 {
                set_chroma_count(pic, at.mb, comp, blk, 0);
            }
        }
        return Ok(());
    }
    for comp in 0..2u8 {
        list.fill(0);
        let n = e.residual(pic, at, Block::ChromaDc(comp), list, 4)?;
        if n > 0 {
            c.chroma_dc_coded |= 1 << comp;
        }
        if let Some(dc) = c.chroma_dc.get_mut(usize::from(comp)) {
            for (d, &v) in dc.iter_mut().zip(list.iter()) {
                *d = v;
            }
        }
    }
    for comp in 0..2u8 {
        for blk in 0..4u8 {
            if cbp != 2 {
                set_chroma_count(pic, at.mb, usize::from(comp), usize::from(blk), 0);
                continue;
            }
            list.fill(0);
            let n = e.residual(pic, at, Block::ChromaAc(comp, blk), list, 15)?;
            set_chroma_count(pic, at.mb, usize::from(comp), usize::from(blk), n);
            if n == 0 {
                continue;
            }
            if let Some(out) = c
                .chroma
                .get_mut(usize::from(comp))
                .and_then(|b| b.get_mut(usize::from(blk)))
            {
                place(list, out, &ZIGZAG_4X4, 1);
                if let Some(coded) = c.chroma_coded.get_mut(usize::from(comp)) {
                    *coded |= 1 << blk;
                }
            }
        }
    }
    Ok(())
}
