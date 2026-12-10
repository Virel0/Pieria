//! A block's coefficients (H.262 7.2 to 7.4): variable length decoding, the inverse scan and
//! inverse quantisation, done together as each coefficient is read, then saturation and
//! mismatch control.

use crate::bits::Bits;
use crate::tables::{Coef, Tables};
use crate::vlc::Vlc;

/// A slice that can't be decoded further: a code no table has, a value out of range, or data
/// that ends early. The macroblocks it leaves undone are concealed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Corrupt;

/// A block of reconstructed coefficients `F[v][u]`, row by row, and which rows hold any.
#[derive(Debug, Clone)]
pub(crate) struct Block {
    pub(crate) f: [i32; 64],
    /// Bit v set where row v holds a nonzero coefficient.
    pub(crate) rows: u8,
    /// Bit u set where column u does.
    pub(crate) cols: u8,
    /// The sum of the coefficients' magnitudes.
    pub(crate) sum: i32,
}

impl Default for Block {
    fn default() -> Self {
        Self {
            f: [0; 64],
            rows: 0,
            cols: 0,
            sum: 0,
        }
    }
}

impl Block {
    /// Clears the rows that hold coefficients, ready for the next block.
    pub(crate) fn clear(&mut self) {
        for (row, v) in self.f.as_chunks_mut::<8>().0.iter_mut().zip(0..8) {
            if self.rows & (1 << v) != 0 {
                row.fill(0);
            }
        }
        self.rows = 0;
        self.cols = 0;
        self.sum = 0;
    }
}

/// What a block's coefficients are read and scaled with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Setup<'a> {
    /// The scan: each place in it, the coefficient's place in the block.
    pub(crate) scan: &'a [u8; 64],
    /// The weighting matrix `W[w]`, row by row.
    pub(crate) weights: &'a [u8; 64],
    /// `quantiser_scale`.
    pub(crate) scale: i32,
}

/// What an intra block's DC coefficient is read with (7.2.1, 7.4.1).
#[derive(Debug)]
pub(crate) struct Dc<'a> {
    /// Whether the block is a luma block, which Table B.12 codes; B.13 codes chroma.
    pub(crate) luma: bool,
    /// `dct_dc_pred[cc]`.
    pub(crate) predictor: &'a mut i32,
    /// `intra_dc_mult`.
    pub(crate) mult: i32,
}

/// Reads an intra block: its DC differential, added to the predictor and multiplied by
/// `intra_dc_mult`, then its other coefficients from `table` (Table 7-3).
pub(crate) fn intra(
    bits: &mut Bits<'_>,
    t: &Tables,
    s: &Setup<'_>,
    table: &Vlc<Coef>,
    dc: Dc<'_>,
    out: &mut Block,
) -> Result<(), Corrupt> {
    let Dc {
        luma,
        predictor,
        mult: dc_mult,
    } = dc;
    let sizes = if luma { &t.dc_size[0] } else { &t.dc_size[1] };
    let size = u32::from(sizes.read(bits).ok_or(Corrupt)?);
    let diff = if size == 0 {
        0
    } else {
        let v = bits.read(size) as i32;
        let half = 1 << (size - 1);
        if v >= half { v } else { v + 1 - 2 * half }
    };
    *predictor += diff;
    let dc = (*predictor * dc_mult).clamp(-2048, 2047);
    let mut parity = dc;
    if let Some(f) = out.f.first_mut() {
        *f = dc;
    }
    out.rows = u8::from(dc != 0);
    out.cols = out.rows;
    out.sum = dc.abs();
    coefficients(bits, table, s, 1, true, &mut parity, out)?;
    mismatch(parity, out);
    Ok(())
}

/// Reads a non-intra block from Table B.14, whose first coefficient may be the short code `1s`
/// for a run of 0 and a level of 1 (7.2.2.2).
pub(crate) fn non_intra(
    bits: &mut Bits<'_>,
    table: &Vlc<Coef>,
    s: &Setup<'_>,
    out: &mut Block,
) -> Result<(), Corrupt> {
    let mut parity = 0;
    let mut n = 0;
    if bits.peek(1) == 1 {
        let negative = bits.read(2) & 1 == 1;
        let level = if negative { -1 } else { 1 };
        place(s, 0, level, false, &mut parity, out);
        n = 1;
    }
    coefficients(bits, table, s, n, false, &mut parity, out)?;
    mismatch(parity, out);
    Ok(())
}

/// Reads coefficients from place `n` of the scan to End of block (7.2.2.4), each scaled and
/// saturated as it lands (7.4.2, 7.4.3), `parity` keeping the sum's lowest bit.
fn coefficients(
    bits: &mut Bits<'_>,
    table: &Vlc<Coef>,
    s: &Setup<'_>,
    mut n: usize,
    intra: bool,
    parity: &mut i32,
    out: &mut Block,
) -> Result<(), Corrupt> {
    loop {
        let window = bits.peek(32);
        let (code, len) = table.lookup(window).ok_or(Corrupt)?;
        let (run, level) = if code.run < Coef::END.run {
            // The sign follows the code: one more bit of the same window.
            bits.skip(len + 1);
            let level = i32::from(code.level);
            let negative = (window << len) >> 31 == 1;
            (usize::from(code.run), if negative { -level } else { level })
        } else if code == Coef::END {
            bits.skip(len);
            return Ok(());
        } else {
            // Table B.16: a 6-bit run and a 12-bit signed level, 0 and -2048 not allowed.
            bits.skip(len);
            let run = bits.read(6) as usize;
            let level = ((bits.read(12) << 20) as i32) >> 20;
            if level == 0 || level == -2048 {
                return Err(Corrupt);
            }
            (run, level)
        };
        n += run;
        if n > 63 {
            return Err(Corrupt);
        }
        place(s, n, level, intra, parity, out);
        n += 1;
    }
}

/// Scales a coefficient at place `n` of the scan and puts it in the block (7.4.2.3, 7.4.3).
#[inline]
fn place(s: &Setup<'_>, n: usize, level: i32, intra: bool, parity: &mut i32, out: &mut Block) {
    let at = usize::from(s.scan.get(n).copied().unwrap_or(0));
    let w = i32::from(s.weights.get(at).copied().unwrap_or(0));
    let k = if intra { 0 } else { level.signum() };
    let f = (((2 * level + k) * w * s.scale) / 32).clamp(-2048, 2047);
    *parity ^= f;
    if let Some(c) = out.f.get_mut(at) {
        *c = f;
    }
    let nonzero = u8::from(f != 0);
    out.rows |= nonzero << (at / 8);
    out.cols |= nonzero << (at % 8);
    out.sum += f.abs();
}

/// Mismatch control (7.4.4): if the coefficients sum to an even number, the lowest bit of
/// `F[7][7]` is toggled. Only the sum's lowest bit matters, which `parity` holds.
fn mismatch(parity: i32, out: &mut Block) {
    if parity & 1 == 0
        && let Some(last) = out.f.last_mut()
    {
        *last ^= 1;
        out.sum += 1;
        let nonzero = u8::from(*last != 0);
        out.rows |= nonzero << 7;
        out.cols |= nonzero << 7;
    }
}

#[cfg(test)]
mod tests;
