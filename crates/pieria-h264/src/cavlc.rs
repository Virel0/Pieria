//! CAVLC (ITU-T H.264, 9.2): residual blocks coded with context-adaptive variable-length codes,
//! and the macroblock layer of CAVLC slices ([`mb`]).

use crate::bits::{Ahead, Bits, Peek};
use crate::error::Corrupt;
use crate::layer::Levels;
use crate::sample::Sample;

pub(crate) mod mb;
mod runs;
mod tables;

use runs::{RUN_BEFORE, SHORT_RUN_BEFORE, TOTAL_ZEROS, TOTAL_ZEROS_CHROMA_DC};
use tables::{COEFF_TOKEN, Lut, SHORT_COEFF_TOKEN, Vlc};

/// The code of `lut` at the reader's position, read past; None where no code starts so.
#[inline]
fn lookup(bits: &mut impl Peek, lut: &Lut) -> Result<Vlc, Corrupt> {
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
// Each depth is compiled apart, which leaves the compiler several callers: always inlined, as
// where there was one, since a call here costs 8-bit streams up to 2 % more instructions.
#[inline(always)]
fn coeff_token(bits: &mut Ahead<'_>, nc: i32) -> Result<(u8, u8), Corrupt> {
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
    // A token of eight bits at most is found by the next eight; a longer one by its zeros.
    let short = SHORT_COEFF_TOKEN
        .get(table)
        .and_then(|t| t.get((bits.peek32() >> 24) as usize))
        .copied()
        .filter(|e| e.len > 0);
    if let Some(e) = short {
        bits.skip(u32::from(e.len));
        return Ok((e.a, e.b));
    }
    let lut = COEFF_TOKEN.get(table).ok_or(Corrupt)?;
    let e = lookup(bits, lut)?;
    Ok((e.a, e.b))
}

/// `levelCode` (9.2.2.1) of a level whose prefix is `prefix`, 14 or more, read past, with
/// `suffix_length` as it stands: the long codes, apart from the short ones' few instructions.
#[cold]
fn long_level_code(bits: &mut Ahead<'_>, prefix: u32, suffix_length: u32) -> i64 {
    let suffix_size = match prefix {
        14 if suffix_length == 0 => 4,
        15.. => prefix - 3,
        _ => suffix_length,
    };
    let suffix = i64::from(bits.read(suffix_size));
    let mut code = (i64::from(prefix.min(15)) << suffix_length) + suffix;
    if prefix >= 15 && suffix_length == 0 {
        code += 15;
    }
    if prefix >= 16 {
        code += (1 << (prefix - 3)) - 4096;
    }
    code
}

/// The levels of a block's nonzero coefficients (9.2.2), highest frequency first, into
/// `levels`, each within what the levels of samples `S` go to.
fn levels_of<S: Sample>(
    bits: &mut Ahead<'_>,
    ones: u8,
    total: u8,
    levels: &mut [i32; 16],
) -> Result<(), Corrupt> {
    let mut suffix_length: u32 = if total > 10 && ones < 3 { 1 } else { 0 };
    let (signs, rest) = levels
        .get_mut(..usize::from(total))
        .and_then(|l| l.split_at_mut_checked(usize::from(ones)))
        .ok_or(Corrupt)?;
    for level in signs {
        *level = if bits.bit() { -1 } else { 1 };
    }
    // The first level after fewer than three trailing ones can't be ±1: its code is 2 more.
    let mut more = if ones < 3 { 2 } else { 0 };
    for level in rest {
        let ahead = bits.peek32();
        let prefix = ahead.leading_zeros();
        if prefix > 28 {
            return Err(Corrupt);
        }
        let code = if prefix < 14 {
            // A short code's suffix, six bits at most, is in the bits looked at with its
            // prefix: both are passed at once.
            let after = u64::from(ahead << (prefix + 1));
            let suffix = (after >> (32 - suffix_length)) as u32;
            bits.skip(prefix + 1 + suffix_length);
            i64::from((prefix << suffix_length) + suffix)
        } else {
            bits.skip(prefix + 1);
            long_level_code(bits, prefix, suffix_length)
        } + more;
        more = 0;
        // An even code is a positive level, an odd one a negative: (code + 2) >> 1 either way.
        let size = (code + 2) >> 1;
        let value = if code % 2 == 0 { size } else { -size };
        *level = value.clamp(-i64::from(S::COEFFS), i64::from(S::COEFFS) - 1) as i32;
        if suffix_length == 0 {
            suffix_length = 1;
        }
        if size > (3 << (suffix_length - 1)) && suffix_length < 6 {
            suffix_length += 1;
        }
    }
    Ok(())
}

/// [`levels_of`] at 8 bits.
#[cfg(test)]
fn levels(
    bits: &mut Ahead<'_>,
    ones: u8,
    total: u8,
    levels: &mut [i32; 16],
) -> Result<(), Corrupt> {
    levels_of::<u8>(bits, ones, total, levels)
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
    let out: Levels<'_> = Levels {
        out: coeffs,
        scan: &crate::tables::CODED_ORDER,
        scale: None,
    };
    residual_block_into(bits, nc, max, out)
}

/// [`residual_block`] putting the levels in `out`; only the nonzero levels are written. The
/// block's codes are read with the bits ahead held in a register ([`Ahead`]).
pub(crate) fn residual_block_into<S: Sample>(
    bits: &mut Bits<'_>,
    nc: i32,
    max: usize,
    out: Levels<'_, S>,
) -> Result<u8, Corrupt> {
    let mut ahead = Ahead::new(bits);
    let total = block_codes(&mut ahead, nc, max, out);
    ahead.end(bits);
    total
}

/// The codes of [`residual_block_into`], from `bits`.
#[inline(always)]
fn block_codes<S: Sample>(
    bits: &mut Ahead<'_>,
    nc: i32,
    max: usize,
    mut out: Levels<'_, S>,
) -> Result<u8, Corrupt> {
    let (ones, total) = coeff_token(bits, nc)?;
    if total == 0 {
        return Ok(0);
    }
    if usize::from(total) > max {
        return Err(Corrupt);
    }
    let mut level = [0; 16];
    levels_of::<S>(bits, ones, total, &mut level)?;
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
    // Each level's place is worked out first and the levels put in a loop of their own,
    // which then holds nothing of the reader: what scaling a level needs stays in registers.
    let mut position = usize::from(total) + usize::from(zeros_left);
    let mut places = [0u8; 16];
    for (i, place) in places.iter_mut().enumerate().take(usize::from(total)) {
        // Coefficient i, highest frequency first, sits after the zeros still left below it.
        position -= 1;
        *place = position as u8;
        if i + 1 < usize::from(total) && zeros_left > 0 {
            let table = usize::from(zeros_left.min(7)) - 1;
            let run = match SHORT_RUN_BEFORE.get(table) {
                // Up to six zeros left, a code is three bits at most: found by the next three.
                Some(short) => {
                    let e = short
                        .get((bits.peek32() >> 29) as usize)
                        .copied()
                        .ok_or(Corrupt)?;
                    bits.skip(u32::from(e.len));
                    e.a
                }
                None => lookup(bits, RUN_BEFORE.get(table).ok_or(Corrupt)?)?.a,
            };
            if run > zeros_left {
                return Err(Corrupt);
            }
            zeros_left -= run;
            position -= usize::from(run);
        }
    }
    let coded = usize::from(total);
    if let (Some(places), Some(levels)) = (places.get(..coded), level.get(..coded)) {
        out.put_all(places, levels);
    }
    Ok(total)
}

#[cfg(test)]
mod tests;
