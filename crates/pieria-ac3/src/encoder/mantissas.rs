//! Mantissas (ETSI TS 102 366, 7.2.11 and 7.2.13; 6.3 for what the decoder makes of them):
//! each coefficient is scaled up by its exponent and quantized as its bit allocation pointer
//! says. Pointers 1 to 5 pick the symmetric quantizers of 3, 5, 7, 11 and 15 levels, rounded
//! to the nearest level; those of 3, 5 and 11 levels are grouped three, three and two to a
//! code, written where the group's first mantissa falls. Pointers 6 to 15 pick two's complement
//! numbers of 5 to 16 bits, rounded.

use super::writer::Sink;
use crate::allocation::BINS;

/// Bits of the asymmetric quantizers by pointer (table 6.18).
const BITS: [u32; 16] = [0, 0, 0, 0, 0, 0, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16];

/// `2^e` for each exponent `e`.
const SCALE: [f32; 25] = scales();

#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; e runs from 0 to 24 over a 25-entry table"
)]
const fn scales() -> [f32; 25] {
    let mut table = [0f32; 25];
    let mut e = 0;
    let mut value = 1f32;
    while e < 25 {
        table[e] = value;
        value *= 2.0;
        e += 1;
    }
    table
}

/// The bits of a block's mantissas, counted: those that stand alone, and how many there are of
/// each grouped quantizer, side by side in 16-bit fields of one number (`alone`, then pointers
/// 1, 2 and 4), so counting a mantissa is one addition. A block has at most 7 × 256 mantissas
/// of at most 16 bits, 28,672 bits, so no field reaches the next.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    fields: u64,
}

/// What counting a mantissa of pointer `bap` adds to a [`Tally`]: its bits if it stands alone
/// (table 6.18's for pointers 6 to 15), else one in its group's field.
pub(crate) const fn counted(bap: u8) -> u64 {
    match bap {
        1 => 1 << 16,
        2 => 1 << 32,
        4 => 1 << 48,
        3 => 3,
        5 => 4,
        6..=13 => bap as u64 - 1,
        14 => 14,
        15 => 16,
        _ => 0,
    }
}

impl Tally {
    /// Counts one mantissa of pointer `bap`.
    #[cfg(test)]
    pub(crate) fn add(&mut self, bap: u8) {
        self.add_counted(counted(bap));
    }

    /// Counts one mantissa, given as [`counted`] gives it.
    #[inline(always)]
    pub(crate) fn add_counted(&mut self, counted: u64) {
        self.fields += counted;
    }

    /// The bits the block's mantissas take, groups included.
    pub(crate) fn bits(&self) -> usize {
        let field = |at: u32| ((self.fields >> at) & 0xffff) as usize;
        let (alone, n1, n2, n4) = (field(0), field(16), field(32), field(48));
        alone + 5 * n1.div_ceil(3) + 7 * n2.div_ceil(3) + 7 * n4.div_ceil(2)
    }
}

/// One code waiting to be written: its value and width.
type Item = (u32, u32);

/// Quantizes a block's mantissas and writes them in order, groups in their first member's
/// place.
#[derive(Debug, Clone, Default)]
pub(crate) struct Mantissas {
    items: Vec<Item>,
    /// The open group of each grouped quantizer (3, 5 and 11 levels): its item and how many
    /// codes it holds.
    open: [Option<(usize, u32)>; 3],
}

impl Mantissas {
    /// Adds a channel's mantissas: `coefficients` scaled by `exponents` and quantized by `baps`,
    /// for bins `start` to `end`.
    pub(crate) fn add(
        &mut self,
        coefficients: &[f32; BINS],
        exponents: &[u8; BINS],
        baps: &[u8; BINS],
        (start, end): (usize, usize),
    ) {
        let bins = coefficients.iter().zip(exponents).zip(baps);
        for ((&c, &e), &bap) in bins.take(end).skip(start) {
            if bap == 0 {
                continue;
            }
            let m = c * SCALE.get(usize::from(e)).copied().unwrap_or(1.0);
            match bap {
                1 => self.grouped(0, symmetric(m, 3), 3, 3, 5),
                2 => self.grouped(1, symmetric(m, 5), 5, 3, 7),
                3 => self.items.push((symmetric(m, 7), 3)),
                4 => self.grouped(2, symmetric(m, 11), 11, 2, 7),
                5 => self.items.push((symmetric(m, 15), 4)),
                b => {
                    let bits = BITS.get(usize::from(b)).copied().unwrap_or(16);
                    self.items.push((asymmetric(m, bits), bits));
                }
            }
        }
    }

    /// Adds `code` to the open group of quantizer `slot`, opening one if none is: a group of
    /// `size` codes of `levels` levels, written in `width` bits.
    fn grouped(&mut self, slot: usize, code: u32, levels: u32, size: u32, width: u32) {
        let Some(open) = self.open.get_mut(slot) else {
            return;
        };
        match open {
            Some((at, held)) => {
                if let Some(item) = self.items.get_mut(*at) {
                    item.0 = item.0 * levels + code;
                }
                *held += 1;
                if *held == size {
                    *open = None;
                }
            }
            None => {
                *open = Some((self.items.len(), 1));
                self.items.push((code, width));
            }
        }
    }

    /// Writes the block's mantissas to `s` and empties the list. A group left short at the
    /// block's end is completed with zero codes, which the decoder ignores.
    pub(crate) fn write(&mut self, s: &mut impl Sink) {
        let sizes = [(3u32, 3u32), (5, 3), (11, 2)];
        for (open, (levels, size)) in self.open.iter_mut().zip(sizes) {
            if let Some((at, held)) = open.take()
                && let Some(item) = self.items.get_mut(at)
            {
                item.0 *= levels.pow(size - held);
            }
        }
        for &(value, width) in &self.items {
            s.put(value, width);
        }
        self.items.clear();
    }
}

/// The code of the level of a symmetric quantizer of `levels` levels nearest to `m`; level `q`
/// stands for `(2q − (levels − 1))/levels`.
fn symmetric(m: f32, levels: u32) -> u32 {
    let l = levels as f32;
    // Clamped at 0 first, the conversion's truncation is the floor (and takes NaN to 0)
    // without a call to the library's `floor`, which processors without SSE4.1 lack.
    let q = ((m * l + l) * 0.5).max(0.0) as u32;
    q.min(levels - 1)
}

/// The `bits`-bit two's complement code nearest to `m`, in steps of 2^−(bits − 1).
fn asymmetric(m: f32, bits: u32) -> u32 {
    let top = (1i32 << (bits - 1)) as f32;
    let y = m * top;
    // Rounded half away from zero, as `round` does, by truncating after adding a half.
    let q = if y >= 0.0 {
        (y + 0.5) as i32
    } else {
        (y - 0.5) as i32
    };
    let q = q.clamp(-(1 << (bits - 1)), (1 << (bits - 1)) - 1);
    (q as u32) & ((1u32 << bits) - 1)
}

#[cfg(test)]
mod tests;
