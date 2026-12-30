//! A block's coefficients (H.262 7.2 to 7.4): variable length decoding, the inverse scan and
//! inverse quantisation, done together as each coefficient is read, then saturation and
//! mismatch control.

use crate::bits::{Bits, Window};
use crate::tables::{Coef, Coefs, Tables};

/// A slice that can't be decoded further: a code no table has, a value out of range, or data
/// that ends early. The macroblocks it leaves undone are concealed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Corrupt;

/// A block of reconstructed coefficients `F[v][u]`, row by row, and what the transform wants
/// to know of them.
#[derive(Debug, Clone)]
pub(crate) struct Block {
    pub(crate) f: [i32; 64],
    /// Bit v set where row v holds a nonzero coefficient.
    pub(crate) rows: u8,
    /// Bit u set where column u does.
    pub(crate) cols: u8,
    /// The sum of the coefficients' magnitudes.
    pub(crate) sum: i32,
    /// Where the nonzero coefficients are, in the order they were read, the first `count`;
    /// (7, 7) may be listed after mismatch control has made it zero.
    pub(crate) list: [u8; 64],
    pub(crate) count: usize,
    /// The scan and scaling the last block was read with.
    quant: Quant,
}

/// Each place of a scan's coefficient's place in the block, and its weight times
/// `quantiser_scale`, for the scan, weighting matrix and scale in `key`.
#[derive(Debug, Clone)]
struct Quant {
    key: Option<(usize, usize, i32)>,
    at: [u8; 64],
    scale: [i32; 64],
}

impl Default for Block {
    fn default() -> Self {
        Self {
            f: [0; 64],
            rows: 0,
            cols: 0,
            sum: 0,
            list: [0; 64],
            count: 0,
            quant: Quant {
                key: None,
                at: [0; 64],
                scale: [0; 64],
            },
        }
    }
}

impl Block {
    /// Clears the coefficients, ready for the next block: every nonzero one is listed.
    pub(crate) fn clear(&mut self) {
        for &at in self.list.get(..self.count).unwrap_or_default() {
            if let Some(f) = self.f.get_mut(usize::from(at)) {
                *f = 0;
            }
        }
        self.rows = 0;
        self.cols = 0;
        self.sum = 0;
        self.count = 0;
    }

    /// Lists a nonzero coefficient at `at`.
    #[inline(always)]
    fn list(&mut self, at: usize) {
        if let Some(l) = self.list.get_mut(self.count) {
            *l = at as u8;
            self.count += 1;
        }
    }

    /// Puts each value of `coefficients` at its place, 0 to 63, which holds nothing yet, and notes what
    /// [`Block::note`] would, a zero's row and column too.
    #[inline(always)]
    pub(crate) fn fill(&mut self, coefficients: impl Iterator<Item = (u8, i32)>) {
        let (mut rows, mut cols, mut sum) = (u32::from(self.rows), u32::from(self.cols), self.sum);
        let list = self.list.get_mut(self.count..).unwrap_or_default();
        let mut count = 0;
        for (l, (at, value)) in list.iter_mut().zip(coefficients) {
            let at = at % 64;
            *l = at;
            if let Some(f) = self.f.get_mut(usize::from(at)) {
                *f = value;
            }
            rows |= 1 << (at / 8);
            cols |= 1 << (at % 8);
            sum += value.abs();
            count += 1;
        }
        self.count += count;
        (self.rows, self.cols, self.sum) = (rows as u8, cols as u8, sum);
    }

    /// Flips the lowest bit of the coefficient at (7, 7).
    pub(crate) fn flip_last(&mut self) {
        if let Some(f) = self.f.last_mut() {
            let listed = *f != 0;
            *f ^= 1;
            if !listed {
                self.list(63);
            }
        }
    }

    /// The same where [`Block::fill`] may have listed a zero there.
    pub(crate) fn flip_last_filled(&mut self) {
        let listed = self.list.get(..self.count).unwrap_or_default();
        if !listed.contains(&63) {
            self.list(63);
        }
        if let Some(f) = self.f.last_mut() {
            *f ^= 1;
        }
    }

    /// A block of `coefficients`, each a place and a value, listed in the order given as reading
    /// them would: values saturated to [-2048, 2047], a place's second value passed over, and
    /// zeros not listed but at (7, 7), where mismatch control can leave one.
    pub(crate) fn from_coefficients(coefficients: &[(usize, i32)]) -> Self {
        let mut b = Self::default();
        for &(at, v) in coefficients {
            let listed = b
                .list
                .get(..b.count)
                .unwrap_or_default()
                .contains(&(at as u8));
            if let Some(f) = b.f.get_mut(at)
                && !listed
                && (v != 0 || at == 63)
            {
                *f = v.clamp(-2048, 2047);
                b.list(at);
            }
        }
        b.note();
        b
    }

    /// Notes the rows and columns that hold a coefficient and their magnitudes' sum, from the
    /// list.
    pub(crate) fn note(&mut self) {
        let (mut rows, mut cols, mut sum) = (0u8, 0u8, 0);
        for &at in self.list.get(..self.count).unwrap_or_default() {
            let f = self.f.get(usize::from(at)).copied().unwrap_or(0);
            let nonzero = u8::from(f != 0);
            rows |= nonzero << (at / 8);
            cols |= nonzero << (at % 8);
            sum += f.abs();
        }
        (self.rows, self.cols, self.sum) = (rows, cols, sum);
    }

    /// Makes [`Quant`] the one for `s`, if it isn't.
    #[inline]
    fn quant(&mut self, s: &Setup<'_>) {
        let key = (s.scan.as_ptr().addr(), s.weights.as_ptr().addr(), s.scale);
        if self.quant.key == Some(key) {
            return;
        }
        let q = &mut self.quant;
        for ((at, scale), &place) in q.at.iter_mut().zip(q.scale.iter_mut()).zip(s.scan) {
            *at = place;
            *scale = i32::from(s.weights.get(usize::from(place)).copied().unwrap_or(0)) * s.scale;
        }
        q.key = Some(key);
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
    /// Whether the block is MPEG-1 video's, whose escapes and mismatch control differ.
    pub(crate) mpeg1: bool,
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
    table: &Coefs,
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
    if dc != 0 {
        out.list(0);
    }
    out.quant(s);
    if s.mpeg1 {
        coefficients::<true>(bits, table, 1, true, &mut parity, out)?;
    } else {
        coefficients::<false>(bits, table, 1, true, &mut parity, out)?;
        mismatch(parity, out);
    }
    out.note();
    Ok(())
}

/// Reads a non-intra block from Table B.14, whose first coefficient may be the short code `1s`
/// for a run of 0 and a level of 1 (7.2.2.2).
pub(crate) fn non_intra(
    bits: &mut Bits<'_>,
    table: &Coefs,
    s: &Setup<'_>,
    out: &mut Block,
) -> Result<(), Corrupt> {
    let mut parity = 0;
    let mut n = 0;
    out.quant(s);
    if bits.peek(1) == 1 {
        let negative = bits.read(2) & 1 == 1;
        let level = if negative { -1 } else { 1 };
        let mut notes = Notes {
            parity,
            count: out.count,
        };
        if s.mpeg1 {
            put::<true>(0, level, false, &mut notes, out);
        } else {
            put::<false>(0, level, false, &mut notes, out);
        }
        (parity, out.count) = (notes.parity, notes.count);
        n = 1;
    }
    if s.mpeg1 {
        coefficients::<true>(bits, table, n, false, &mut parity, out)?;
    } else {
        coefficients::<false>(bits, table, n, false, &mut parity, out)?;
        mismatch(parity, out);
    }
    out.note();
    Ok(())
}

/// Reads coefficients from place `n` of the scan to End of block (7.2.2.4), each scaled and
/// saturated as it lands (7.4.2, 7.4.3), `parity` keeping the sum's lowest bit. The reader and
/// what the block notes are kept in locals while it runs, and put back however it ends.
fn coefficients<const MPEG1: bool>(
    bits: &mut Bits<'_>,
    table: &Coefs,
    n: usize,
    intra: bool,
    parity: &mut i32,
    out: &mut Block,
) -> Result<(), Corrupt> {
    let mut r = Window::new(bits);
    let mut notes = Notes {
        parity: *parity,
        count: out.count,
    };
    let result = read_coefficients::<MPEG1>(&mut r, table, n, intra, &mut notes, out);
    r.finish(bits);
    *parity = notes.parity;
    out.count = notes.count;
    result
}

/// What reading a block notes beside its coefficients: the parity of their sum and how many
/// are listed.
struct Notes {
    parity: i32,
    count: usize,
}

/// [`coefficients`]' loop.
#[inline(always)]
fn read_coefficients<const MPEG1: bool>(
    bits: &mut Window<'_>,
    table: &Coefs,
    mut n: usize,
    intra: bool,
    notes: &mut Notes,
    out: &mut Block,
) -> Result<(), Corrupt> {
    loop {
        let window = bits.peek();
        let short = table.short(window);
        let (run, level) = if short.len > 0 {
            bits.skip(short.len);
            if short.run == Coef::END.run {
                return Ok(());
            }
            (usize::from(short.run), short.level)
        } else {
            let (code, len) = table.vlc.lookup(window).ok_or(Corrupt)?;
            if code.run < Coef::END.run {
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
                let level = if MPEG1 {
                    mpeg1_level(bits)
                } else {
                    ((bits.read(12) << 20) as i32) >> 20
                };
                if level == 0 || level == if MPEG1 { -256 } else { -2048 } {
                    return Err(Corrupt);
                }
                (run, level)
            }
        };
        n += run;
        if n > 63 {
            return Err(Corrupt);
        }
        put::<MPEG1>(n, level, intra, notes, out);
        n += 1;
    }
}

/// The level after an escape's run in MPEG-1 video (D.9.3), its layout as observed
/// (`docs/observations/mpeg1.md`): 8 signed bits, or where those hold 0 or -128, 8 more for a
/// level from 1 to 255 or from -256 to -1.
fn mpeg1_level(bits: &mut Window<'_>) -> i32 {
    match ((bits.read(8) << 24) as i32) >> 24 {
        0 => bits.read(8) as i32,
        -128 => bits.read(8) as i32 - 256,
        level => level,
    }
}

/// Reads past an MPEG-2 block without keeping its coefficients, failing where [`intra`], for a block
/// of luma or not where `dc` says, or [`non_intra`], where it's none, would.
pub(crate) fn pass(
    bits: &mut Bits<'_>,
    t: &Tables,
    table: &Coefs,
    dc: Option<bool>,
) -> Result<(), Corrupt> {
    let mut n = 0;
    if let Some(luma) = dc {
        let sizes = if luma { &t.dc_size[0] } else { &t.dc_size[1] };
        let size = sizes.read(bits).ok_or(Corrupt)?;
        bits.skip(u32::from(size));
        n = 1;
    } else if bits.peek(1) == 1 {
        // The short first code and its sign (7.2.2.2).
        bits.skip(2);
        n = 1;
    }
    let mut r = Window::new(bits);
    let result = pass_coefficients(&mut r, table, n);
    r.finish(bits);
    result
}

/// [`read_coefficients`] for [`pass`].
fn pass_coefficients(bits: &mut Window<'_>, table: &Coefs, mut n: usize) -> Result<(), Corrupt> {
    loop {
        let window = bits.peek();
        let short = table.short(window);
        let run = if short.len > 0 {
            bits.skip(short.len);
            short.run
        } else {
            let (code, len) = table.vlc.lookup(window).ok_or(Corrupt)?;
            let sign = u32::from(code.run < Coef::END.run);
            bits.skip(len + sign);
            if code == Coef::ESCAPE {
                let run = bits.read(6) as u8;
                // A level of 0 or -2048 (Table B.16).
                if bits.read(12) & 0x7FF == 0 {
                    return Err(Corrupt);
                }
                run
            } else {
                code.run
            }
        };
        if run == Coef::END.run {
            return Ok(());
        }
        n += usize::from(run);
        if n > 63 {
            return Err(Corrupt);
        }
        n += 1;
    }
}

/// Scales a coefficient at place `n` of the scan and puts it in the block (7.4.2.3, 7.4.3), by
/// the block's [`Quant`]: `(2 * level + k) * W * quantiser_scale / 32`, saturated. MPEG-1's
/// mismatch control first takes one off an even value's magnitude (D.9.1).
#[inline(always)]
fn put<const MPEG1: bool>(n: usize, level: i32, intra: bool, notes: &mut Notes, out: &mut Block) {
    let at = out.quant.at.get(n).copied().unwrap_or(0);
    let scale = out.quant.scale.get(n).copied().unwrap_or(0);
    let k = if intra { 0 } else { level.signum() };
    let mut f = ((2 * level + k) * scale) / 32;
    if MPEG1 && f & 1 == 0 {
        f -= f.signum();
    }
    let f = f.clamp(-2048, 2047);
    notes.parity ^= f;
    if let Some(c) = out.f.get_mut(usize::from(at)) {
        *c = f;
    }
    if let Some(l) = out.list.get_mut(notes.count) {
        *l = at;
    }
    notes.count += usize::from(f != 0 && notes.count < 64);
}

/// Mismatch control (7.4.4): if the coefficients sum to an even number, the lowest bit of
/// `F[7][7]` is toggled. Only the sum's lowest bit matters, which `parity` holds.
fn mismatch(parity: i32, out: &mut Block) {
    if parity & 1 == 0 {
        out.flip_last();
    }
}

#[cfg(test)]
mod tests;
