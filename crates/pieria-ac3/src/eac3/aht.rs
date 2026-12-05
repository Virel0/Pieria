//! The adaptive hybrid transform (ETSI TS 102 366, E.2.4): a channel whose exponents come once
//! a frame may code each bin's six mantissas, one per block, as six coefficients of a DCT across
//! the blocks, all of them in block 0. A high-efficiency bit allocation pointer (`hebap`, table
//! E.2.1) picks a six-dimensional vector quantizer for the coarsest steps, and for the others a
//! scalar one whose small values may be amplified by a gain sent per bin (gain-adaptive
//! quantization, GAQ). The decoder reads them, inverts the DCT, and hands each block its bins.

use pieria_core::Error;

use crate::allocation::BINS;
use crate::bits::Bits;
use crate::mantissa::{self, Dither};
use crate::state::Set;

mod vq;
mod vq7;

/// The blocks of a frame that uses the transform: always six.
pub(crate) const BLOCKS: usize = 6;

/// One channel's mantissas for each block, before its exponents scale them.
pub(crate) type Planes = [[f32; BINS]; BLOCKS];

/// Table E.2.1: the high-efficiency bit allocation pointer by address.
pub(crate) const HEBAP: [u8; 64] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 8, 8, 8, 9, 9, 9, 10, 10, 10, 10, 11, 11, 11, 11, 12, 12, 12, 12,
    13, 13, 13, 13, 14, 14, 14, 14, 15, 15, 15, 15, 16, 16, 16, 16, 17, 17, 17, 17, 18, 18, 18, 18,
    18, 18, 18, 18, 19, 19, 19, 19, 19, 19, 19, 19, 19,
];

/// Table E.2.2: the bits of a vector's index for `hebap` 1 to 7.
pub(crate) const VQ_BITS: [u32; 7] = [2, 3, 4, 5, 7, 8, 9];

/// Table E.2.2: the bits of a scalar mantissa, `m`, for `hebap` 8 to 19.
pub(crate) const GAQ_BITS: [u32; 12] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16];

/// Table E.2.6: the remapping constant `a` with no gain, for `hebap` 8 to 19 (`b` is 0).
const REMAP_1: [u16; 12] = [
    0x1249, 0x0889, 0x0421, 0x0208, 0x0102, 0x0081, 0x0040, 0x0020, 0x0010, 0x0008, 0x0002, 0x0000,
];

/// Table E.2.6: `a`, then `b` for a large mantissa that isn't negative and for one that is, with
/// a gain of 2 and of 4, for `hebap` 8 to 16.
const REMAP_2: [[u16; 3]; 9] = [
    [0xd555, 0x4000, 0xeaab],
    [0xc925, 0x4000, 0xd249],
    [0xc444, 0x4000, 0xc889],
    [0xc211, 0x4000, 0xc421],
    [0xc104, 0x4000, 0xc208],
    [0xc081, 0x4000, 0xc102],
    [0xc040, 0x4000, 0xc081],
    [0xc020, 0x4000, 0xc040],
    [0xc010, 0x4000, 0xc020],
];
const REMAP_4: [[u16; 3]; 9] = [
    [0xedb7, 0x2000, 0xfb6e],
    [0xe666, 0x2000, 0xeccd],
    [0xe319, 0x2000, 0xe632],
    [0xe186, 0x2000, 0xe30c],
    [0xe0c2, 0x2000, 0xe183],
    [0xe060, 0x2000, 0xe0c1],
    [0xe030, 0x2000, 0xe060],
    [0xe018, 0x2000, 0xe030],
    [0xe00c, 0x2000, 0xe018],
];

/// A 16-bit two's complement fraction.
fn fraction(word: u16) -> f32 {
    f32::from(word as i16) / 32768.0
}

/// The `n`-bit two's complement `code` as a fraction: −1 to just under 1.
fn signed(code: u32, n: u32) -> f32 {
    let shift = 32 - n;
    ((code << shift) as i32 >> shift) as f32 / (1u32 << (n - 1)) as f32
}

/// Reads one channel's mantissas for all six blocks, as `set`'s high-efficiency pointers say
/// (E.1.2.4's `chgaqmod` to `pre_chmant`), into `out`, the DCT inverted (E.2.4.5).
pub(crate) fn read(r: &mut Bits<'_>, set: &Set, out: &mut Planes) -> Result<(), Error> {
    let (start, end) = (set.start.min(BINS), set.end.min(BINS));
    let baps = set.bap.get(start..end).unwrap_or_default();
    let gains = gains(r, baps)?;
    let idct = idct();
    for (i, &hebap) in baps.iter().enumerate() {
        let mut x = [0f32; BLOCKS];
        match hebap {
            0 => {}
            1..=7 => {
                let bits = VQ_BITS.get(usize::from(hebap) - 1).copied().unwrap_or(0);
                let index = r.read(bits)? as usize;
                let table = vectors(hebap);
                let vector = table.get(index * BLOCKS..(index + 1) * BLOCKS);
                for (x, &v) in x.iter_mut().zip(vector.unwrap_or_default()) {
                    *x = fraction(v);
                }
            }
            _ => {
                let gain = gains.get(i).copied().unwrap_or(1);
                for x in &mut x {
                    *x = scalar(r, hebap, gain)?;
                }
            }
        }
        for (block, row) in out.iter_mut().zip(&idct) {
            if let Some(slot) = block.get_mut(start + i) {
                *slot = x.iter().zip(row).map(|(x, c)| x * c).sum();
            }
        }
    }
    Ok(())
}

/// The vectors for `hebap` 1 to 7 (tables E.3.1 to E.3.7).
fn vectors(hebap: u8) -> &'static [u16] {
    match hebap {
        1 => &vq::HEBAP_1,
        2 => &vq::HEBAP_2,
        3 => &vq::HEBAP_3,
        4 => &vq::HEBAP_4,
        5 => &vq::HEBAP_5,
        6 => &vq::HEBAP_6,
        _ => &vq7::HEBAP_7,
    }
}

/// `gaqmod` and the gains (E.2.4.2, E.2.4.4.2): each bin's gain, 1, 2 or 4. Bins whose pointer
/// is from 8 to 11 (`gaqmod` 1) or 16 (2 and 3) take a gain from the bit stream, in order: a
/// bit each, or a 5-bit code for each three.
fn gains(r: &mut Bits<'_>, baps: &[u8]) -> Result<[u8; BINS], Error> {
    let mode = r.read(2)?;
    let mut gains = [1u8; BINS];
    if mode == 0 {
        return Ok(gains);
    }
    let last = if mode == 1 { 11 } else { 16 };
    let active = baps
        .iter()
        .zip(&mut gains)
        .filter(|(b, _)| (8..=last).contains(*b));
    let mut triple = [1u8; 3];
    for (n, (_, gain)) in active.enumerate() {
        *gain = match mode {
            1 => 1 << r.read(1)?,
            2 => 1 << (2 * r.read(1)?),
            _ => {
                if n % 3 == 0 {
                    let code = r.read(5)?;
                    if code > 26 {
                        return Err(Error::Invalid {
                            at: r.at(),
                            what: "an E-AC-3 gain triple past 26",
                        });
                    }
                    // Table E.2.4: 0, 1 and 2 stand for gains of 1, 2 and 4.
                    triple = [code / 9, code % 9 / 3, code % 3].map(|m| 1 << m);
                }
                triple.get(n % 3).copied().unwrap_or(1)
            }
        };
    }
    Ok(gains)
}

/// One scalar mantissa of a bin with pointer `hebap` (8 to 19) and `gain` (table E.2.5): with a
/// gain of 1, `m` bits remapped to a symmetric quantizer; with 2 or 4, a short code divided by
/// the gain, or the short code's most negative value as a tag and a large mantissa after it,
/// remapped (table E.2.6).
fn scalar(r: &mut Bits<'_>, hebap: u8, gain: u8) -> Result<f32, Error> {
    let i = usize::from(hebap.saturating_sub(8));
    let m = GAQ_BITS.get(i).copied().unwrap_or(16);
    if gain == 1 {
        let x = signed(r.read(m)?, m);
        let a = REMAP_1.get(i).copied().map_or(0.0, fraction);
        return Ok(x + a * x);
    }
    let (small, large, table) = if gain == 2 {
        (m - 1, m - 1, &REMAP_2)
    } else {
        (m - 2, m, &REMAP_4)
    };
    let code = r.read(small)?;
    if code != 1 << (small - 1) {
        return Ok(signed(code, small) / f32::from(gain));
    }
    let x = signed(r.read(large)?, large);
    let [a, positive, negative] = table.get(i).copied().unwrap_or_default().map(fraction);
    Ok(x + a * x + if x >= 0.0 { positive } else { negative })
}

/// The inverse DCT of E.2.4.5 as a matrix: block `m`'s mantissa is the sum over `j` of
/// `√2 · R_j · cos(j(2m + 1)π/12)` times coefficient `j`, with `R_0` = 1/√2 and the rest 1.
fn idct() -> [[f32; BLOCKS]; BLOCKS] {
    std::array::from_fn(|m| {
        std::array::from_fn(|j| {
            let r = if j == 0 {
                std::f64::consts::FRAC_1_SQRT_2
            } else {
                1.0
            };
            let angle = (j * (2 * m + 1)) as f64 * std::f64::consts::PI / 12.0;
            (std::f64::consts::SQRT_2 * r * angle.cos()) as f32
        })
    })
}

/// Block `block`'s coefficients of a channel read by [`read`]: its mantissas scaled by its
/// exponents, and dither for bins without bits when `dither` is given, as for AC-3 (6.3.4).
pub(crate) fn coefficients(
    planes: &Planes,
    set: &Set,
    block: usize,
    mut dither: Option<&mut Dither>,
    out: &mut [f32; BINS],
) {
    let (start, end) = (set.start.min(BINS), set.end.min(BINS));
    out.get_mut(..start).unwrap_or_default().fill(0.0);
    out.get_mut(end..).unwrap_or_default().fill(0.0);
    let Some(plane) = planes.get(block) else {
        return;
    };
    let bins = (start..end).zip(out.get_mut(start..end).unwrap_or_default());
    for (bin, slot) in bins {
        let bap = set.bap.get(bin).copied().unwrap_or(0);
        let value = match dither.as_deref_mut() {
            Some(d) if bap == 0 => d.next(),
            _ => plane.get(bin).copied().unwrap_or(0.0),
        };
        *slot = value * mantissa::scale(set.exponents.get(bin).copied().unwrap_or(0));
    }
}

#[cfg(test)]
mod tests;
