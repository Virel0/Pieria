//! Coding a transform block's coefficients: `coeffs( )` (5.11.39) with the CDF selection of
//! 8.3.2 for `all_zero`, `eob_pt_*`, `eob_extra`, `coeff_base_eob`, `coeff_base`, `coeff_br` and
//! `dc_sign`, and the transform type (5.11.47). Square transforms of the 2D class only.

use pieria_core::Error;

use crate::cdf::{Cdfs, at};
use crate::ec::Sink;
use crate::quant::end_of_block;
use crate::tables::{
    COEFF_BASE_CTX_OFFSET, INTER_INV_SET1, INTER_INV_SET2, INTER_INV_SET3, INTRA_INV_SET1,
    INTRA_INV_SET2, MAG_REF_OFFSET, SIG_REF_DIFF_OFFSET, inter_set, scan,
};

/// `NUM_BASE_LEVELS + COEFF_BASE_RANGE` (3): levels above it continue in Exp-Golomb.
const GOLOMB_ABOVE: u32 = 14;

/// The above and left level and DC sign contexts of each plane (`AboveLevelContext`,
/// `AboveDcContext`, `LeftLevelContext`, `LeftDcContext`), by 4 × 4 column or row of the plane.
#[derive(Debug, Clone)]
pub(crate) struct Contexts {
    above_level: [Vec<u8>; 3],
    above_dc: [Vec<u8>; 3],
    left_level: [Vec<u8>; 3],
    left_dc: [Vec<u8>; 3],
}

impl Contexts {
    /// Cleared contexts for a frame of `mi_cols` × `mi_rows` 4 × 4 blocks, with room for
    /// blocks that run past its edge (`clear_above_context`).
    pub(crate) fn new(mi_cols: usize, mi_rows: usize) -> Self {
        let cols = mi_cols + 32;
        let rows = mi_rows + 32;
        Self {
            above_level: std::array::from_fn(|_| vec![0; cols]),
            above_dc: std::array::from_fn(|_| vec![0; cols]),
            left_level: std::array::from_fn(|_| vec![0; rows]),
            left_dc: std::array::from_fn(|_| vec![0; rows]),
        }
    }

    /// The `n` above contexts of `plane` from column `x4`: the levels, then the DC signs.
    pub(crate) fn above(&self, plane: usize, x4: usize, n: usize) -> [&[u8]; 2] {
        [&self.above_level, &self.above_dc].map(|lists| {
            let list = lists.get(plane).map_or(&[][..], Vec::as_slice);
            list.get(x4..x4 + n).unwrap_or(&[])
        })
    }

    /// Sets the above contexts of `plane` from column `x4` to `levels` and `dcs`, as
    /// [`Contexts::above`] gave them.
    pub(crate) fn set_above(&mut self, plane: usize, x4: usize, [levels, dcs]: [&[u8]; 2]) {
        for (lists, from) in [(&mut self.above_level, levels), (&mut self.above_dc, dcs)] {
            let into = lists
                .get_mut(plane)
                .and_then(|l| l.get_mut(x4..x4 + from.len()));
            if let Some(into) = into {
                into.copy_from_slice(from);
            }
        }
    }

    /// `clear_left_context( )`, at the start of each superblock row.
    pub(crate) fn clear_left(&mut self) {
        for list in self.left_level.iter_mut().chain(&mut self.left_dc) {
            list.fill(0);
        }
    }

    /// Sets `n` contexts of `plane` from column `x4` and row `y4` to `level` and `dc`.
    fn set(&mut self, plane: usize, x4: usize, y4: usize, n: usize, level: u8, dc: u8) {
        let lists = [
            (&mut self.above_level, x4, level),
            (&mut self.above_dc, x4, dc),
            (&mut self.left_level, y4, level),
            (&mut self.left_dc, y4, dc),
        ];
        for (list, from, value) in lists {
            if let Some(slice) = list.get_mut(plane).and_then(|l| l.get_mut(from..from + n)) {
                slice.fill(value);
            }
        }
    }

    /// `reset_block_context( bw4, bh4 )` for the skipped square block of `n` 4 × 4 blocks at
    /// `r`, `c`, 4:2:0.
    pub(crate) fn reset_block(&mut self, r: usize, c: usize, n: usize) {
        self.set(0, c, r, n, 0, 0);
        for plane in 1..3 {
            self.set(plane, c >> 1, r >> 1, ((c + n) >> 1) - (c >> 1), 0, 0);
        }
    }
}

/// One transform block to code.
pub(crate) struct Coded<'a> {
    /// 0 for luma, 1 and 2 for chroma.
    pub(crate) plane: usize,
    /// Its position in the plane, in 4 × 4 blocks.
    pub(crate) x4: usize,
    /// See `x4`.
    pub(crate) y4: usize,
    /// `4 << tx` samples square.
    pub(crate) tx: usize,
    /// `PlaneTxType`.
    pub(crate) kind: u8,
    /// `YMode`, the context of an intra block's luma transform type.
    pub(crate) y_mode: u8,
    /// `is_inter`.
    pub(crate) inter: bool,
    /// The levels, by rows.
    pub(crate) levels: &'a [i32],
}

/// The frame-wide values coefficient coding depends on.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    /// `MiCols`.
    pub(crate) mi_cols: usize,
    /// `MiRows`.
    pub(crate) mi_rows: usize,
    /// `base_q_idx`.
    pub(crate) qindex: u8,
}

/// Codes `b` (5.11.39) and updates the contexts.
pub(crate) fn write(
    w: &mut impl Sink,
    cdfs: &mut Cdfs,
    ctx: &mut Contexts,
    f: Frame,
    b: &Coded<'_>,
) -> Result<(), Error> {
    let tx = b.tx;
    let w4 = 1usize << tx;
    let ptype = usize::from(b.plane > 0);
    let eob = end_of_block(b.levels, tx);
    let skip_ctx = all_zero_context(ctx, f, b);
    w.symbol(
        usize::from(eob == 0),
        at(&mut cdfs.coeff.txb_skip, tx * 13 + skip_ctx, 3)?,
    );
    if eob == 0 {
        ctx.set(b.plane, b.x4, b.y4, w4, 0, 0);
        return Ok(());
    }
    if b.plane == 0 {
        transform_type(w, cdfs, f, b)?;
    }
    write_eob(w, cdfs, tx, ptype, eob)?;
    let order = scan(tx);
    let mut quant = vec![0u32; w4 * w4 * 16];
    for c in (0..eob).rev() {
        let pos = usize::from(order.get(c).copied().unwrap_or(0));
        let level = b.levels.get(pos).copied().unwrap_or(0).unsigned_abs();
        if c == eob - 1 {
            let n = (4 << tx) * (4 << tx);
            let ctx = if c == 0 {
                0
            } else if c <= n / 8 {
                1
            } else if c <= n / 4 {
                2
            } else {
                3
            };
            let cdf = at(
                &mut cdfs.coeff.coeff_base_eob,
                (tx * 2 + ptype) * 4 + ctx,
                4,
            )?;
            w.symbol(level.min(3) as usize - 1, cdf);
        } else {
            let ctx = base_context(&quant, tx, pos);
            let cdf = at(&mut cdfs.coeff.coeff_base, (tx * 2 + ptype) * 42 + ctx, 5)?;
            w.symbol(level.min(3) as usize, cdf);
        }
        if level > 2 {
            let ctx = br_context(&quant, tx, pos);
            let mut rest = level - 3;
            for _ in 0..4 {
                let br = rest.min(3);
                w.symbol(
                    br as usize,
                    at(
                        &mut cdfs.coeff.coeff_br,
                        (tx.min(3) * 2 + ptype) * 21 + ctx,
                        5,
                    )?,
                );
                rest -= br;
                if br < 3 {
                    break;
                }
            }
        }
        if let Some(q) = quant.get_mut(pos) {
            *q = level.min(GOLOMB_ABOVE + 1);
        }
    }
    let (cul_level, dc_category) = signs(w, cdfs, ctx, f, b, eob)?;
    ctx.set(b.plane, b.x4, b.y4, w4, cul_level, dc_category);
    Ok(())
}

/// The signs and the Exp-Golomb remainders, in scan order; gives `culLevel` and `dcCategory`.
fn signs(
    w: &mut impl Sink,
    cdfs: &mut Cdfs,
    ctx: &Contexts,
    f: Frame,
    b: &Coded<'_>,
    eob: usize,
) -> Result<(u8, u8), Error> {
    let ptype = usize::from(b.plane > 0);
    let order = scan(b.tx);
    let mut cul_level: u64 = 0;
    let mut dc_category = 0;
    for c in 0..eob {
        let pos = usize::from(order.get(c).copied().unwrap_or(0));
        let value = b.levels.get(pos).copied().unwrap_or(0);
        let level = value.unsigned_abs();
        if level == 0 {
            continue;
        }
        if c == 0 {
            let cdf = at(
                &mut cdfs.coeff.dc_sign,
                ptype * 3 + dc_sign_context(ctx, f, b),
                3,
            )?;
            w.symbol(usize::from(value < 0), cdf);
        } else {
            w.bool(value < 0);
        }
        if level > GOLOMB_ABOVE {
            golomb(w, level - GOLOMB_ABOVE);
        }
        if pos == 0 {
            dc_category = if value < 0 { 1 } else { 2 };
        }
        cul_level += u64::from(level & 0xF_FFFF);
    }
    Ok((cul_level.min(63) as u8, dc_category))
}

/// `x`, at least 1, in the Exp-Golomb code of 5.11.39: `length - 1` zeros, a one, then the bits
/// of `x` below its top one.
fn golomb(w: &mut impl Sink, x: u32) {
    let length = 32 - x.leading_zeros();
    // The zeros, then the one that is the top bit of `x` and the bits below it.
    w.literal(length - 1, 0);
    w.literal(length, x);
}

/// The transform type (5.11.47) of a luma block with coefficients.
fn transform_type(
    w: &mut impl Sink,
    cdfs: &mut Cdfs,
    f: Frame,
    b: &Coded<'_>,
) -> Result<(), Error> {
    if b.inter {
        return inter_transform_type(w, cdfs, f, b);
    }
    // get_tx_set( ) with reduced_tx_set 0: 32 × 32 is DCT only, 16 × 16 TX_SET_INTRA_2.
    if b.tx >= 3 || f.qindex == 0 {
        return Ok(());
    }
    let context = b.tx * 13 + usize::from(b.y_mode);
    if b.tx == 2 {
        let symbol = INTRA_INV_SET2
            .iter()
            .position(|&t| t == b.kind)
            .unwrap_or(1);
        w.symbol(symbol, at(&mut cdfs.tx_set2, context, 6)?);
    } else {
        let symbol = INTRA_INV_SET1
            .iter()
            .position(|&t| t == b.kind)
            .unwrap_or(1);
        w.symbol(symbol, at(&mut cdfs.tx_set1, context, 8)?);
    }
    Ok(())
}

/// `inter_tx_type` (5.11.47), with `reduced_tx_set` 0.
fn inter_transform_type(
    w: &mut impl Sink,
    cdfs: &mut Cdfs,
    f: Frame,
    b: &Coded<'_>,
) -> Result<(), Error> {
    let set = inter_set(b.tx);
    if set == 0 || f.qindex == 0 {
        return Ok(());
    }
    let position = |inverse: &[u8]| {
        inverse
            .iter()
            .position(|&t| t == b.kind)
            .ok_or(Error::Invalid {
                at: 0,
                what: "AV1 encoder: a transform type outside its set",
            })
    };
    let k = &mut cdfs.inter;
    match set {
        1 => w.symbol(position(&INTER_INV_SET1)?, at(&mut k.tx_set1, b.tx, 17)?),
        2 => w.symbol(position(&INTER_INV_SET2)?, &mut k.tx_set2),
        _ => w.symbol(position(&INTER_INV_SET3)?, at(&mut k.tx_set3, b.tx, 3)?),
    }
    Ok(())
}

/// The end of block: `eob_pt_*`, `eob_extra` and the `eob_extra_bit`s.
fn write_eob(
    w: &mut impl Sink,
    cdfs: &mut Cdfs,
    tx: usize,
    ptype: usize,
    eob: usize,
) -> Result<(), Error> {
    let eob_pt = if eob == 1 {
        1
    } else {
        (usize::BITS - (eob - 1).leading_zeros()) as usize + 1
    };
    let k = &mut cdfs.coeff;
    // The transform class is 2D, so the eob_pt_16 to eob_pt_256 context is 0.
    let cdf = match tx {
        0 => at(&mut k.eob_pt_16, ptype * 2, 6)?,
        1 => at(&mut k.eob_pt_64, ptype * 2, 8)?,
        2 => at(&mut k.eob_pt_256, ptype * 2, 10)?,
        _ => at(&mut k.eob_pt_1024, ptype, 12)?,
    };
    w.symbol(eob_pt - 1, cdf);
    if eob_pt >= 3 {
        let offset = eob - (1 << (eob_pt - 2)) - 1;
        let shift = eob_pt - 3;
        let cdf = at(&mut k.eob_extra, (tx * 2 + ptype) * 9 + shift, 3)?;
        w.symbol((offset >> shift) & 1, cdf);
        for i in 1..eob_pt - 2 {
            w.bool((offset >> (shift - i)) & 1 == 1);
        }
    }
    Ok(())
}

/// The `all_zero` context (8.3.2) of a block whose transform covers it whole.
fn all_zero_context(ctx: &Contexts, f: Frame, b: &Coded<'_>) -> usize {
    if b.plane == 0 {
        // `bw == w && bh == h`: every luma block here has one transform its size.
        return 0;
    }
    let sub = usize::from(b.plane > 0);
    let (max_x4, max_y4) = (f.mi_cols >> sub, f.mi_rows >> sub);
    let n = 1usize << b.tx;
    let any = |level: &Vec<u8>, dc: &Vec<u8>, from: usize, max: usize| {
        (from..(from + n).min(max))
            .any(|i| level.get(i).copied().unwrap_or(0) | dc.get(i).copied().unwrap_or(0) != 0)
    };
    let empty = Vec::new();
    let level = ctx.above_level.get(b.plane).unwrap_or(&empty);
    let dc = ctx.above_dc.get(b.plane).unwrap_or(&empty);
    let above = any(level, dc, b.x4, max_x4);
    let level = ctx.left_level.get(b.plane).unwrap_or(&empty);
    let dc = ctx.left_dc.get(b.plane).unwrap_or(&empty);
    let left = any(level, dc, b.y4, max_y4);
    7 + usize::from(above) + usize::from(left)
}

/// The `dc_sign` context (8.3.2).
fn dc_sign_context(ctx: &Contexts, f: Frame, b: &Coded<'_>) -> usize {
    let sub = usize::from(b.plane > 0);
    let (max_x4, max_y4) = (f.mi_cols >> sub, f.mi_rows >> sub);
    let n = 1usize << b.tx;
    let tally = |dc: &Vec<u8>, from: usize, max: usize| -> i32 {
        (from..(from + n).min(max))
            .map(|i| match dc.get(i).copied().unwrap_or(0) {
                1 => -1,
                2 => 1,
                _ => 0,
            })
            .sum()
    };
    let empty = Vec::new();
    let above = ctx.above_dc.get(b.plane).unwrap_or(&empty);
    let left = ctx.left_dc.get(b.plane).unwrap_or(&empty);
    let sign = tally(above, b.x4, max_x4) + tally(left, b.y4, max_y4);
    match sign {
        s if s < 0 => 1,
        s if s > 0 => 2,
        _ => 0,
    }
}

/// `get_coeff_base_ctx( )` (8.3.2) of the 2D class, not at the end of block.
fn base_context(quant: &[u32], tx: usize, pos: usize) -> usize {
    let bwl = tx + 2;
    let size = 1usize << bwl;
    let (row, col) = (pos >> bwl, pos & (size - 1));
    if row == 0 && col == 0 {
        return 0;
    }
    let mut mag = 0;
    for &[dr, dc] in SIG_REF_DIFF_OFFSET.as_chunks::<2>().0.iter().take(5) {
        let (rr, rc) = (row + usize::from(dr), col + usize::from(dc));
        if rr < size && rc < size {
            mag += quant.get((rr << bwl) + rc).copied().unwrap_or(0).min(3);
        }
    }
    let ctx = ((mag + 1) >> 1).min(4) as usize;
    let offset = COEFF_BASE_CTX_OFFSET
        .get(tx * 25 + row.min(4) * 5 + col.min(4))
        .copied()
        .unwrap_or(0);
    ctx + usize::from(offset)
}

/// The `coeff_br` context (8.3.2) of the 2D class.
fn br_context(quant: &[u32], tx: usize, pos: usize) -> usize {
    let bwl = tx + 2;
    let size = 1usize << bwl;
    let (row, col) = (pos >> bwl, pos & (size - 1));
    let mut mag = 0;
    for &[dr, dc] in MAG_REF_OFFSET.as_chunks::<2>().0.iter().take(3) {
        let (rr, rc) = (row + usize::from(dr), col + usize::from(dc));
        if rr < size && rc < size {
            mag += quant
                .get(rr * size + rc)
                .copied()
                .unwrap_or(0)
                .min(GOLOMB_ABOVE + 1);
        }
    }
    let mag = ((mag + 1) >> 1).min(6) as usize;
    if pos == 0 {
        mag
    } else if row < 2 && col < 2 {
        mag + 7
    } else {
        mag + 14
    }
}
