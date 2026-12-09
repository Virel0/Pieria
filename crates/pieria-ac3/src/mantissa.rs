//! Mantissas (ETSI TS 102 366, 6.3): read as their bit allocation pointers say, ungrouped,
//! dequantised and scaled by their exponents into transform coefficients. Zero-bit mantissas
//! become dither or zero as the channel's `dithflag` says (6.3.4).

use pieria_core::Error;

use crate::allocation::BINS;
use crate::bits::Bits;
use crate::state::Set;

/// `2^−e` for each exponent `e`.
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
        value /= 2.0;
        e += 1;
    }
    table
}

/// Mantissa bits by bit allocation pointer for the asymmetric quantizers, 6 to 15 (table 6.18).
const BITS: [u32; 16] = [0, 0, 0, 0, 0, 0, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16];

/// How an asymmetric mantissa (6.3.2) becomes a value: `bits` bits, a two's complement number
/// once shifted up by `unused` and back, times `step`, 2^−(bits − 1).
#[derive(Debug, Clone, Copy, Default)]
struct Asymmetric {
    bits: u32,
    unused: u32,
    step: f32,
}

/// The 7-level and 15-level quantizers' values by code (tables 6.21 and 6.23).
const SEVEN: [f32; 7] = levels::<7>();
const FIFTEEN: [f32; 15] = levels::<15>();

/// Every value of a quantizer of `L` levels.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; m runs over the table"
)]
const fn levels<const L: usize>() -> [f32; L] {
    let mut table = [0f32; L];
    let mut m = 0;
    while m < L {
        table[m] = level(m, L);
        m += 1;
    }
    table
}

/// The asymmetric quantizers by bit allocation pointer, 6 to 15; the others' entries are
/// unused.
const ASYMMETRIC: [Asymmetric; 16] = asymmetric();

/// Builds [`ASYMMETRIC`] from [`BITS`].
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; bap runs over the table"
)]
const fn asymmetric() -> [Asymmetric; 16] {
    let mut table = [Asymmetric {
        bits: 0,
        unused: 0,
        step: 0.0,
    }; 16];
    let mut bap = 6;
    while bap < 16 {
        let bits = BITS[bap];
        let step = 1.0 / (1u32 << (bits - 1)) as f32;
        table[bap] = Asymmetric {
            bits,
            unused: 32 - bits,
            step,
        };
        bap += 1;
    }
    table
}

/// The three mantissas of each 3-level group code, 0 to 26 (6.3.5).
const THREE: [[f32; 3]; 27] = groups::<27, 3, 3>();
/// The three mantissas of each 5-level group code, 0 to 124.
const FIVE: [[f32; 3]; 125] = groups::<125, 3, 5>();
/// The two mantissas of each 11-level group code, 0 to 120.
const ELEVEN: [[f32; 2]; 121] = groups::<121, 2, 11>();

/// The value of code `m` of a symmetric quantizer of `levels` levels (tables 6.19 to 6.23):
/// `2·(m − (levels − 1)/2) / levels`.
const fn level(m: usize, levels: usize) -> f32 {
    (2 * m as i32 - (levels as i32 - 1)) as f32 / levels as f32
}

/// Every group code of `N` codes, each `K` mantissas of `L` levels, first mantissa most
/// significant: 9a + 3b + c, 25a + 5b + c, 11a + b.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; code and k run over the table"
)]
const fn groups<const N: usize, const K: usize, const L: usize>() -> [[f32; K]; N] {
    let mut table = [[0f32; K]; N];
    let mut code = 0;
    while code < N {
        let mut rest = code;
        let mut k = K;
        while k > 0 {
            k -= 1;
            table[code][k] = level(rest % L, L);
            rest /= L;
        }
        code += 1;
    }
    table
}

/// The most bits a mantissa of each bit allocation pointer can take: a whole group for the
/// first of a group.
const MOST_BITS: [usize; 16] = [0, 5, 7, 3, 7, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16];

/// The scale of dither: uniform from −1 to 1 times 0.707 (6.3.4), out of a 32-bit integer.
const DITHER: f32 = 0.707 / 2_147_483_648.0;

/// The pseudo-random numbers of dither. The specification asks only for a reasonably random
/// sequence; this is a 32-bit linear congruential generator (the multiplier and increment of
/// Numerical Recipes), whose top bits are used, started afresh in each frame from the frame's
/// CRC words, so a frame decodes to the same samples wherever decoding begins.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Dither(u32);

impl Dither {
    /// A generator started from `seed`.
    pub(crate) fn new(seed: u32) -> Self {
        Self(seed)
    }

    /// The next dither value, from −0.707 to 0.707.
    #[inline]
    pub(crate) fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 as i32 as f32 * DITHER
    }
}

/// Grouped mantissas waiting to be used: groups span channels within a block (6.3.5), so the
/// state lives for a whole block.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Groups {
    three: [f32; 3],
    three_left: usize,
    five: [f32; 3],
    five_left: usize,
    eleven: [f32; 2],
    eleven_left: usize,
}

impl Groups {
    /// The next 3-level mantissa, reading a group of three when none is waiting.
    fn three<const CHECKED: bool>(&mut self, r: &mut Bits<'_>) -> Result<f32, Error> {
        if self.three_left == 0 {
            let code = take::<CHECKED>(r, 5)?;
            self.three = *THREE
                .get(code as usize)
                .ok_or_else(|| invalid(r, "a 3-level mantissa group past 26"))?;
            self.three_left = 3;
        }
        self.three_left -= 1;
        Ok(self.three.get(2 - self.three_left).copied().unwrap_or(0.0))
    }

    /// The next 5-level mantissa.
    fn five<const CHECKED: bool>(&mut self, r: &mut Bits<'_>) -> Result<f32, Error> {
        if self.five_left == 0 {
            let code = take::<CHECKED>(r, 7)?;
            self.five = *FIVE
                .get(code as usize)
                .ok_or_else(|| invalid(r, "a 5-level mantissa group past 124"))?;
            self.five_left = 3;
        }
        self.five_left -= 1;
        Ok(self.five.get(2 - self.five_left).copied().unwrap_or(0.0))
    }

    /// The next 11-level mantissa.
    fn eleven<const CHECKED: bool>(&mut self, r: &mut Bits<'_>) -> Result<f32, Error> {
        if self.eleven_left == 0 {
            let code = take::<CHECKED>(r, 7)?;
            self.eleven = *ELEVEN
                .get(code as usize)
                .ok_or_else(|| invalid(r, "an 11-level mantissa group past 120"))?;
            self.eleven_left = 2;
        }
        self.eleven_left -= 1;
        Ok(self
            .eleven
            .get(1 - self.eleven_left)
            .copied()
            .unwrap_or(0.0))
    }
}

/// Reads the mantissas of `set`'s bins into `out` as coefficients, scaled by their exponents,
/// and zeroes the bins outside them. Zero-bit mantissas take dither from `dither` if given, and
/// are zero otherwise.
pub(crate) fn read(
    r: &mut Bits<'_>,
    set: &Set,
    groups: &mut Groups,
    dither: Option<&mut Dither>,
    out: &mut [f32; BINS],
) -> Result<(), Error> {
    let (start, end) = (set.start.min(BINS), set.end.min(BINS));
    out.get_mut(..start).unwrap_or_default().fill(0.0);
    out.get_mut(end..).unwrap_or_default().fill(0.0);
    let baps = set.bap.get(start..end).unwrap_or_default();
    // When the frame surely holds every bit these mantissas can take, no read needs checking:
    // surely when it holds 16 bits a bin, the most any takes, and otherwise when it holds
    // what their pointers allow, counted only then.
    let surely = || {
        let most: usize = baps
            .iter()
            .map(|&b| MOST_BITS.get(usize::from(b)).copied().unwrap_or(16))
            .sum();
        most <= r.left()
    };
    if baps.len() * 16 <= r.left() || surely() {
        crate::simd::mantissas(r, set, groups, dither, out)
    } else {
        read_bins::<true>(r, set, groups, dither, out)
    }
}

/// [`read`], checking each read against the frame's end if `CHECKED`; unchecked, the twin of
/// `crate::simd`'s, inlined into it.
#[inline(always)]
pub(crate) fn read_bins<const CHECKED: bool>(
    r: &mut Bits<'_>,
    set: &Set,
    groups: &mut Groups,
    dither: Option<&mut Dither>,
    out: &mut [f32; BINS],
) -> Result<(), Error> {
    let (start, end) = (set.start, set.end.min(BINS));
    let bins = set.bap.get(start..end).unwrap_or_default();
    let exponents = set.exponents.get(start..end).unwrap_or_default();
    let out = out.get_mut(start..end).unwrap_or_default();
    let mut dither = dither;
    for ((slot, &bap), &e) in out.iter_mut().zip(bins).zip(exponents) {
        let scale = SCALE.get(usize::from(e)).copied().unwrap_or(0.0);
        let value = if bap >= 6 {
            let q = ASYMMETRIC
                .get(usize::from(bap & 15))
                .copied()
                .unwrap_or_default();
            let code = take::<CHECKED>(r, q.bits)?;
            (code.wrapping_shl(q.unused) as i32).wrapping_shr(q.unused) as f32 * q.step
        } else {
            match bap {
                0 => dither.as_deref_mut().map_or(0.0, Dither::next),
                1 => groups.three::<CHECKED>(r)?,
                2 => groups.five::<CHECKED>(r)?,
                3 => symmetric(&SEVEN, take::<CHECKED>(r, 3)?, r)?,
                4 => groups.eleven::<CHECKED>(r)?,
                _ => symmetric(&FIFTEEN, take::<CHECKED>(r, 4)?, r)?,
            }
        };
        *slot = value * scale;
    }
    Ok(())
}

/// The value of `code` in a quantizer's `table`.
#[inline(always)]
fn symmetric(table: &[f32], code: u32, r: &Bits<'_>) -> Result<f32, Error> {
    table
        .get(code as usize)
        .copied()
        .ok_or_else(|| invalid(r, "a mantissa code past its quantizer's levels"))
}

/// The next `n` bits, checked against the frame's end if `CHECKED`.
#[inline(always)]
fn take<const CHECKED: bool>(r: &mut Bits<'_>, n: u32) -> Result<u32, Error> {
    if CHECKED {
        r.read(n)
    } else {
        Ok(r.read_unchecked(n))
    }
}

/// The scale of exponent `e`, for dither added after decoupling.
pub(crate) fn scale(e: u8) -> f32 {
    SCALE.get(usize::from(e)).copied().unwrap_or(0.0)
}

fn invalid(r: &Bits<'_>, what: &'static str) -> Error {
    Error::Invalid { at: r.at(), what }
}

#[cfg(test)]
mod tests;
