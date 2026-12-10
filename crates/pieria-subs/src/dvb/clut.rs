//! A CLUT family (ETSI EN 300 743, 7.2.4 and 10): its 4-, 16- and 256-entry tables, starting
//! from the default contents and changed by CLUT definition segments.

use pieria_core::Error;

use crate::picture::{Rgba, TRANSPARENT};
use crate::ycbcr::{Matrix, to_rgb};

/// The three tables of one family, as RGBA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Family {
    pub two: [Rgba; 4],
    pub four: [Rgba; 16],
    pub eight: [Rgba; 256],
}

/// Clause 10's shares of full intensity as 8-bit levels, as ffmpeg gives them.
const SIXTH: u8 = 43;
const THIRD: u8 = 85;
const HALF: u8 = 127;
const TWO_THIRDS: u8 = 170;
const FULL: u8 = 255;

/// Clause 10's transparencies as opacities: 50 % and 75 % transparent.
const HALF_CLEAR: u8 = 127;
const THREE_QUARTERS_CLEAR: u8 = 63;

/// Bit `n` (1 first, as clause 10 counts them) of a `width`-bit entry number.
fn bit(entry: usize, n: u32, width: u32) -> bool {
    (entry >> (width - n)) & 1 == 1
}

/// `level` where `on`, else 0.
fn when(on: bool, level: u8) -> u8 {
    if on { level } else { 0 }
}

/// Table 38: transparent, white, black and grey.
fn two_bit(entry: usize) -> Rgba {
    match entry {
        1 => [FULL, FULL, FULL, 255],
        2 => [0, 0, 0, 255],
        3 => [HALF, HALF, HALF, 255],
        _ => TRANSPARENT,
    }
}

/// Table 37: transparent, the full primaries and their mixes, then the same at half intensity.
fn four_bit(entry: usize) -> Rgba {
    let b = |n| bit(entry, n, 4);
    let level = if b(1) { HALF } else { FULL };
    if entry == 0 {
        return TRANSPARENT;
    }
    [when(b(4), level), when(b(3), level), when(b(2), level), 255]
}

/// Table 36: six sections by bits 1 and 5, each mixing the colour bits 2 to 4 and 6 to 8.
fn eight_bit(entry: usize) -> Rgba {
    let b = |n| bit(entry, n, 8);
    if entry == 0 {
        return TRANSPARENT;
    }
    // Red from bits 8 and 4, green from 7 and 3, blue from 6 and 2.
    let mix = |low: bool, high: bool| -> u8 {
        match (b(1), b(5)) {
            (false, _) => when(low, THIRD) + when(high, TWO_THIRDS),
            (true, false) => when(low, SIXTH) + when(high, THIRD) + HALF,
            (true, true) => when(low, SIXTH) + when(high, THIRD),
        }
    };
    let colour = |alpha| [mix(b(8), b(4)), mix(b(7), b(3)), mix(b(6), b(2)), alpha];
    match (b(1), b(5)) {
        (false, false) if !(b(2) || b(3) || b(4)) => [
            when(b(8), FULL),
            when(b(7), FULL),
            when(b(6), FULL),
            THREE_QUARTERS_CLEAR,
        ],
        (false, true) => colour(HALF_CLEAR),
        _ => colour(255),
    }
}

impl Default for Family {
    /// The default contents, tables 36 to 38.
    fn default() -> Self {
        Self {
            two: std::array::from_fn(two_bit),
            four: std::array::from_fn(four_bit),
            eight: std::array::from_fn(eight_bit),
        }
    }
}

/// The RGBA of a CLUT entry's Y, Cr, Cb and T: fully transparent when Y is 0 (7.2.4), else
/// BT.601's colour (the colour space 7.2.4 names) with T, 0 for opaque, taken off full opacity.
pub(super) fn colour(y: u8, cr: u8, cb: u8, t: u8) -> Rgba {
    if y == 0 {
        return TRANSPARENT;
    }
    let [r, g, b] = to_rgb(Matrix::Bt601, y, cb, cr);
    [r, g, b, 255 - t]
}

/// Applies a CLUT definition segment's entries after its ID and version byte: each an entry
/// number, flags saying which tables it's for and whether its values are full range, and then
/// either four bytes of Y, Cr, Cb and T or two bytes of their top six, four, four and two bits.
pub(super) fn define(family: &mut Family, body: &[u8], at: u64) -> Result<(), Error> {
    let mut rest = body.get(2..).ok_or(Error::Truncated { at })?;
    while let Some([entry, flags]) = rest.first_chunk::<2>().copied() {
        let full = flags & 1 == 1;
        let (values, used) = if full {
            let [y, cr, cb, t] = *rest
                .get(2..)
                .and_then(<[u8]>::first_chunk::<4>)
                .ok_or(Error::Truncated { at })?;
            ([y, cr, cb, t], 6)
        } else {
            let [a, b] = *rest
                .get(2..)
                .and_then(<[u8]>::first_chunk::<2>)
                .ok_or(Error::Truncated { at })?;
            let packed = u16::from_be_bytes([a, b]);
            let field = |shift: u16, bits: u16| {
                u8::try_from(((packed >> shift) & ((1 << bits) - 1)) << (8 - bits)).unwrap_or(0)
            };
            ([field(10, 6), field(6, 4), field(2, 4), field(0, 2)], 4)
        };
        let [y, cr, cb, t] = values;
        let rgba = colour(y, cr, cb, t);
        let index = usize::from(entry);
        if flags & 0x80 != 0
            && let Some(slot) = family.two.get_mut(index)
        {
            *slot = rgba;
        }
        if flags & 0x40 != 0
            && let Some(slot) = family.four.get_mut(index)
        {
            *slot = rgba;
        }
        if flags & 0x20 != 0
            && let Some(slot) = family.eight.get_mut(index)
        {
            *slot = rgba;
        }
        rest = rest.get(used..).unwrap_or_default();
    }
    Ok(())
}
