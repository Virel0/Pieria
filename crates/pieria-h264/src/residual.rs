//! A macroblock's residual (ITU-T H.264, 7.3.5.3): which blocks the coded block pattern says are
//! there, read through [`Entropy`] in the order the syntax gives them, and put in raster order
//! in [`Coeffs`]. Each block's count (CAVLC) or flag (CABAC) goes into the picture's grid for
//! the blocks after it.

use crate::error::Corrupt;
use crate::layer::{Block, Entropy, Here, Levels};
use crate::picture::{Current, Layout};
use crate::recon::Coeffs;
use crate::sample::Sample;
use crate::slice::Slice;
use crate::tables::{
    BLOCK_XY, CODED_ORDER, FIELD_4X4, FIELD_8X8, FIELD_8X8_PARTS, ZIGZAG_4X4, ZIGZAG_8X8,
    ZIGZAG_8X8_PARTS, chroma_qp_at,
};
use crate::transform::{LevelScales, Scale};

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

/// Where a macroblock's blocks are in the picture's grids of counts: its first luma block
/// and the luma grid's width, its first chroma block and a chroma grid's width. Worked out
/// once a macroblock, as the macroblock's row and column take a division.
#[derive(Debug, Clone, Copy)]
struct Place {
    luma: usize,
    w4: usize,
    chroma: usize,
    w2: usize,
}

impl Place {
    /// The place of macroblock `mb`.
    fn of(pic: &Current, mb: usize) -> Self {
        Self::at(pic.mbs_x, pic.column_row(mb))
    }

    /// The place of macroblock `mb` in a picture `mbs_x` macroblocks wide.
    #[cfg(test)]
    fn among(mbs_x: usize, mb: usize) -> Self {
        Self::at(mbs_x, (mb % mbs_x, mb / mbs_x))
    }

    /// The place of the macroblock at column `x` and row `y` of a picture `w` macroblocks wide.
    fn at(w: usize, (x, y): (usize, usize)) -> Self {
        let (w4, w2) = (w * 4, w * 2);
        Self {
            luma: 4 * y * w4 + 4 * x,
            w4,
            chroma: 2 * y * w2 + 2 * x,
            w2,
        }
    }
}

/// Sets the count of luma 4x4 block `blk` of the macroblock at `at`.
fn set_count(pic: &mut Current, at: Place, blk: usize, n: u8) {
    let (x, y) = BLOCK_XY.get(blk).copied().unwrap_or((0, 0));
    let i = at.luma + usize::from(y) * at.w4 + usize::from(x);
    if let Some(c) = pic.counts.get_mut(i) {
        *c = n;
    }
}

/// Sets the count of chroma 4x4 block `blk` of component `comp` of the macroblock at `at`.
fn set_chroma_count(pic: &mut Current, at: Place, comp: usize, blk: usize, n: u8) {
    let i = at.chroma + (blk / 2) * at.w2 + blk % 2;
    if let Some(c) = pic.chroma_counts.get_mut(comp).and_then(|g| g.get_mut(i)) {
        *c = n;
    }
}

/// Gives every block of macroblock `mb` the count `n`, a row of the grids at a time.
fn fill(pic: &mut Current, mb: usize, n: u8) {
    let at = Place::of(pic, mb);
    set_rows::<4>(&mut pic.counts, (at.luma, at.w4), n);
    for counts in &mut pic.chroma_counts {
        set_rows::<2>(counts, (at.chroma, at.w2), n);
    }
}

/// Gives the `N` by `N` blocks from block `first` of a grid `width` wide the count `n`.
fn set_rows<const N: usize>(counts: &mut [u8], (first, width): (usize, usize), n: u8) {
    for row in 0..N {
        let at = first + row * width;
        if let Some(blocks) = counts.get_mut(at..).and_then(<[u8]>::first_chunk_mut::<N>) {
            *blocks = [n; N];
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

/// How a macroblock's blocks are scaled as their levels are read: luma 4x4 and 8x8 blocks, and
/// each chroma component's 4x4 blocks, with the lists of an intra or inter macroblock and the
/// component's QP.
struct Scales<'a, S> {
    luma: Option<Scale<'a, S>>,
    luma8: Option<Scale<'a, S>>,
    chroma: [Option<Scale<'a, S>>; 2],
}

/// The scalings of a macroblock of slice `s`, intra or not, at the slice's QP.
fn scales<'a, S: Sample>(s: &Slice<'a>, intra: bool) -> Scales<'a, S> {
    let lists: &'a LevelScales = s.scales;
    let qp = u8::try_from(s.qp + S::QP_BD_OFFSET).unwrap_or(0);
    let four = |list: usize, qp: u8| {
        let table = lists.s4.get(list)?.get(usize::from(qp % 6))?;
        Some(Scale::of_4x4(table, qp))
    };
    let chroma = |comp: usize| {
        let offset = s.chroma_offsets.get(comp).copied().unwrap_or(0);
        let qpc = chroma_qp_at::<S>(qp, offset);
        four(if intra { 1 + comp } else { 4 + comp }, qpc)
    };
    Scales {
        luma: four(if intra { 0 } else { 3 }, qp),
        luma8: lists
            .s8
            .get(usize::from(!intra))
            .and_then(|l| l.get(usize::from(qp % 6)))
            .map(|table| Scale::of_8x8(table, qp)),
        chroma: [chroma(0), chroma(1)],
    }
}

/// Reads the residual of macroblock `at.mb` of slice `s`, whose coded block pattern is `cbp`,
/// which is Intra_16x16 if `i16` and uses 8x8 transforms if `t8`, into `c`, whose blocks are
/// all zero: the levels of the blocks the transforms take scaled, the DC blocks' not.
pub(crate) fn read<E: Entropy>(
    e: &mut E,
    (s, pic): (&Slice<'_>, &mut Current),
    at: Here,
    (cbp, i16, t8): (u8, bool, bool),
    c: &mut Coeffs,
) -> Result<(), Corrupt> {
    // Only nonzero levels are written, so levels a block left behind would be read as this
    // macroblock's.
    debug_assert!(c.is_clear(), "coefficients left from an earlier macroblock");
    let mb = at.mb;
    let place = Place::of(pic, mb);
    let scan = scans(pic.mb(mb).field);
    let scales = scales::<<E::L as Layout>::S>(s, at.intra);
    if i16 {
        let out = Levels {
            out: &mut c.dc,
            scan: scan.s4,
            scale: None,
        };
        let n = e.residual(pic, at, Block::LumaDc, out, 16)?;
        c.dc_coded = n > 0;
    }
    let ac = scan.s4.get(1..).unwrap_or_default();
    for b8 in 0..4u8 {
        if cbp & (1 << b8) == 0 {
            for b4 in 0..4 {
                set_count(pic, place, usize::from(b8 * 4 + b4), 0);
            }
            continue;
        }
        if t8 {
            luma_8x8(e, (pic, place), at, (b8, &scan, &scales), c)?;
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
            let levels = Levels {
                out,
                scan,
                scale: scales.luma,
            };
            let n = e.residual(pic, at, block, levels, max)?;
            set_count(pic, place, usize::from(blk), n);
            if n > 0 {
                c.coded |= 1 << blk;
            }
        }
    }
    chroma(e, (pic, place), at, (cbp >> 4, scan.s4, &scales), c)
}

/// An 8x8 luma block: one block of 64 with CABAC, four interleaved blocks of 16 with CAVLC
/// (7.3.5.3.2's `lumaLevel8x8[4 * i + i4x4]`).
fn luma_8x8<E: Entropy>(
    e: &mut E,
    (pic, place): (&mut Current, Place),
    at: Here,
    (b8, scan, scales): (u8, &Scans, &Scales<'_, <E::L as Layout>::S>),
    c: &mut Coeffs,
) -> Result<(), Corrupt> {
    let Some(out) = c.luma8.get_mut(usize::from(b8)) else {
        return Err(Corrupt);
    };
    let mut any = false;
    if e.cabac() {
        let levels = Levels {
            out,
            scan: scan.s8,
            scale: scales.luma8,
        };
        let n = e.residual(pic, at, Block::Luma8x8(b8), levels, 64)?;
        any = n > 0;
        for b4 in 0..4 {
            set_count(pic, place, usize::from(b8 * 4 + b4), n);
        }
    } else {
        for (b4, scan) in (0..4u8).zip(scan.parts) {
            let levels = Levels {
                out: &mut *out,
                scan,
                scale: scales.luma8,
            };
            let n = e.residual(pic, at, Block::Luma4x4(b8 * 4 + b4), levels, 16)?;
            set_count(pic, place, usize::from(b8 * 4 + b4), n);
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
    (pic, place): (&mut Current, Place),
    at: Here,
    (cbp, s4, scales): (u8, &[u8; 16], &Scales<'_, <E::L as Layout>::S>),
    c: &mut Coeffs,
) -> Result<(), Corrupt> {
    if cbp == 0 {
        for comp in 0..2 {
            for blk in 0..4 {
                set_chroma_count(pic, place, comp, blk, 0);
            }
        }
        return Ok(());
    }
    for (comp, dc) in (0..2u8).zip(c.chroma_dc.iter_mut()) {
        let out = Levels {
            out: dc,
            scan: &CODED_ORDER,
            scale: None,
        };
        let n = e.residual(pic, at, Block::ChromaDc(comp), out, 4)?;
        if n > 0 {
            c.chroma_dc_coded |= 1 << comp;
        }
    }
    let ac = s4.get(1..).unwrap_or_default();
    for ((comp, blocks), scale) in (0..2u8).zip(c.chroma.iter_mut()).zip(scales.chroma) {
        for (blk, out) in (0..4u8).zip(blocks.iter_mut()) {
            if cbp != 2 {
                set_chroma_count(pic, place, usize::from(comp), usize::from(blk), 0);
                continue;
            }
            let levels = Levels {
                out,
                scan: ac,
                scale,
            };
            let n = e.residual(pic, at, Block::ChromaAc(comp, blk), levels, 15)?;
            set_chroma_count(pic, place, usize::from(comp), usize::from(blk), n);
            if n > 0
                && let Some(coded) = c.chroma_coded.get_mut(usize::from(comp))
            {
                *coded |= 1 << blk;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
