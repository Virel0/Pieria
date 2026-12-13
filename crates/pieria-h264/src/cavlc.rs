//! CAVLC (ITU-T H.264, 9.2): residual blocks coded with context-adaptive variable-length codes,
//! and the macroblock layer of CAVLC slices ([`mb`]).

use crate::bits::Bits;
use crate::error::Corrupt;

pub(crate) mod mb;
mod runs;
mod tables;

use runs::{RUN_BEFORE, TOTAL_ZEROS, TOTAL_ZEROS_CHROMA_DC};
use tables::{COEFF_TOKEN, Lut, Vlc};

/// The code of `lut` at the reader's position, read past; None where no code starts so.
#[inline]
fn lookup(bits: &mut Bits<'_>, lut: &Lut) -> Result<Vlc, Corrupt> {
    let w = bits.peek32();
    let zeros = w.leading_zeros().min(16);
    let next = (((u64::from(w) << (zeros + 1)) & 0xFFFF_FFFF) >> 28) as usize;
    let e = lut
        .get(zeros as usize)
        .and_then(|row| row.get(next))
        .copied()
        .filter(|e| e.len > 0)
        .ok_or(Corrupt)?;
    bits.skip(u32::from(e.len));
    Ok(e)
}

/// `coeff_token` for `nc` (9.2.1): `TrailingOnes` and `TotalCoeff`.
fn coeff_token(bits: &mut Bits<'_>, nc: i32) -> Result<(u8, u8), Corrupt> {
    let table = match nc {
        -1 => 3,
        0 | 1 => 0,
        2 | 3 => 1,
        4..=7 => 2,
        // −1 is 4:2:0 chroma DC's alone; other negative values are no nC 9.2.1 gives.
        ..-1 => return Err(Corrupt),
        _ => {
            // A 6-bit fixed-length code: TotalCoeff − 1 and TrailingOnes, with 3 for none.
            let v = bits.read(6);
            if v == 3 {
                return Ok((0, 0));
            }
            let (ones, total) = ((v & 3) as u8, (v >> 2) as u8 + 1);
            return if ones <= total {
                Ok((ones, total))
            } else {
                Err(Corrupt)
            };
        }
    };
    let lut = COEFF_TOKEN.get(table).ok_or(Corrupt)?;
    let e = lookup(bits, lut)?;
    Ok((e.a, e.b))
}

/// The levels of a block's nonzero coefficients (9.2.2), highest frequency first, into
/// `levels`.
fn levels(bits: &mut Bits<'_>, ones: u8, total: u8, levels: &mut [i32; 16]) -> Result<(), Corrupt> {
    let mut suffix_length: u32 = if total > 10 && ones < 3 { 1 } else { 0 };
    for (i, level) in levels.iter_mut().enumerate().take(usize::from(total)) {
        if i < usize::from(ones) {
            *level = if bits.bit() { -1 } else { 1 };
            continue;
        }
        let prefix = bits.peek32().leading_zeros();
        if prefix > 28 {
            return Err(Corrupt);
        }
        bits.skip(prefix + 1);
        let suffix_size = match prefix {
            14 if suffix_length == 0 => 4,
            15.. => prefix - 3,
            _ => suffix_length,
        };
        let suffix = if suffix_size > 0 {
            i64::from(bits.read(suffix_size))
        } else {
            0
        };
        let mut code = (i64::from(prefix.min(15)) << suffix_length) + suffix;
        if prefix >= 15 && suffix_length == 0 {
            code += 15;
        }
        if prefix >= 16 {
            code += (1 << (prefix - 3)) - 4096;
        }
        if i == usize::from(ones) && ones < 3 {
            code += 2;
        }
        let value = if code % 2 == 0 {
            (code + 2) >> 1
        } else {
            (-code - 1) >> 1
        };
        *level = value.clamp(-32768, 32767) as i32;
        if suffix_length == 0 {
            suffix_length = 1;
        }
        if value.abs() > (3 << (suffix_length - 1)) && suffix_length < 6 {
            suffix_length += 1;
        }
    }
    Ok(())
}

/// Reads one `residual_block_cavlc()` (7.3.5.3.2) of at most `max` coefficients with `nc` the
/// neighbours' count (−1 for 4:2:0 chroma DC), putting each level at its place in the list
/// `coeffs` (in the order the bitstream codes them). Gives `TotalCoeff`.
#[cfg(test)]
pub(crate) fn residual_block(
    bits: &mut Bits<'_>,
    nc: i32,
    max: usize,
    coeffs: &mut [i32],
) -> Result<u8, Corrupt> {
    residual_block_into(bits, nc, max, (coeffs, &crate::tables::CODED_ORDER))
}

/// [`residual_block`] putting the level coded `i`-th in `out` at `scan[i]`; only the nonzero
/// levels are written.
pub(crate) fn residual_block_into(
    bits: &mut Bits<'_>,
    nc: i32,
    max: usize,
    (out, scan): (&mut [i32], &[u8]),
) -> Result<u8, Corrupt> {
    let (ones, total) = coeff_token(bits, nc)?;
    if total == 0 {
        return Ok(0);
    }
    if usize::from(total) > max {
        return Err(Corrupt);
    }
    let mut level = [0; 16];
    levels(bits, ones, total, &mut level)?;
    let mut zeros_left = 0;
    if usize::from(total) < max {
        let lut = if max == 4 {
            TOTAL_ZEROS_CHROMA_DC.get(usize::from(total) - 1)
        } else {
            TOTAL_ZEROS.get(usize::from(total) - 1)
        };
        zeros_left = lookup(bits, lut.ok_or(Corrupt)?)?.a;
        if usize::from(zeros_left) + usize::from(total) > max {
            return Err(Corrupt);
        }
    }
    let mut position = usize::from(total) + usize::from(zeros_left);
    for (i, &value) in level.iter().enumerate().take(usize::from(total)) {
        // Coefficient i, highest frequency first, sits after the zeros still left below it.
        position -= 1;
        if let Some(c) = scan
            .get(position)
            .and_then(|&p| out.get_mut(usize::from(p)))
        {
            *c = value;
        }
        if i + 1 < usize::from(total) && zeros_left > 0 {
            let table = usize::from(zeros_left.min(7)) - 1;
            let run = lookup(bits, RUN_BEFORE.get(table).ok_or(Corrupt)?)?.a;
            if run > zeros_left {
                return Err(Corrupt);
            }
            zeros_left -= run;
            position -= usize::from(run);
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests;
