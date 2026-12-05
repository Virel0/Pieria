//! Subframes (RFC 9639, 9.2): the header with its wasted bits, then a constant, verbatim, fixed
//! predictor or linear predictor body, and the partitioned Rice-coded residual of the two
//! predictors.
//!
//! A subframe's samples are `i32`, or `i64` for the one kind that takes 33 bits: the side
//! channel of 32-bit audio. Predictions are worked out in `i64` (see [`predict`]).

use pieria_core::Error;

use crate::bits::Bits;
use crate::predict::{self, Range, Sample};

/// Decodes one subframe of `out.len()` samples, each of `bits` bits before any wasted bits come
/// off (the frame's bit depth, plus one for a side channel), into `out`, wasted bits restored.
pub(crate) fn decode_subframe<S: Sample>(
    r: &mut Bits,
    out: &mut [S],
    bits: u32,
) -> Result<(), Error> {
    if r.read_bit()? {
        return Err(invalid(
            r,
            "a subframe header that doesn't start with a zero bit",
        ));
    }
    let kind = r.read(6)?;
    let wasted = if r.read_bit()? {
        // The count minus one, in unary; it must leave at least one bit per sample.
        let k = r.read_unary(u64::from(bits))? + 1;
        if k >= u64::from(bits) {
            return Err(invalid(r, "wasted bits that leave no bits per sample"));
        }
        k as u32
    } else {
        0
    };
    let depth = bits - wasted;
    match kind {
        0 => out.fill(S::narrow(r.read_signed(depth)?)),
        1 => {
            for x in out.iter_mut() {
                *x = S::narrow(r.read_signed(depth)?);
            }
        }
        8..=12 => fixed(r, out, (kind - 8) as usize, depth)?,
        32..=63 => lpc(r, out, (kind - 31) as usize, depth)?,
        _ => {
            return Err(Error::Unsupported {
                at: r.position(),
                what: "a reserved subframe type",
            });
        }
    }
    if wasted > 0 {
        // Within `bits` bits again, as the samples were within `bits - wasted`.
        for x in out.iter_mut() {
            *x = S::narrow((*x).into() << wasted);
        }
    }
    Ok(())
}

/// The warm-up samples of a predictor of `order`, into the start of `out`.
fn warm_up<S: Sample>(r: &mut Bits, out: &mut [S], order: usize, depth: u32) -> Result<(), Error> {
    let (warm, _) = split(r, out, order)?;
    for x in warm.iter_mut() {
        *x = S::narrow(r.read_signed(depth)?);
    }
    Ok(())
}

/// A fixed predictor subframe of `order` 0 to 4 (RFC 9639, 9.2.5).
fn fixed<S: Sample>(r: &mut Bits, out: &mut [S], order: usize, depth: u32) -> Result<(), Error> {
    warm_up(r, out, order, depth)?;
    residual(r, out, order)?;
    predict::fixed(out, order, Range::new(depth, r.position()))
}

/// A linear predictor subframe of `order` 1 to 32 (RFC 9639, 9.2.6).
fn lpc<S: Sample>(r: &mut Bits, out: &mut [S], order: usize, depth: u32) -> Result<(), Error> {
    warm_up(r, out, order, depth)?;
    let precision = r.read(4)? + 1;
    if precision == 16 {
        return Err(invalid(r, "the forbidden coefficient precision"));
    }
    let shift = r.read_signed(5)?;
    if shift < 0 {
        return Err(invalid(r, "a negative prediction shift"));
    }
    // The coefficients come newest sample first; held oldest first, to match the window of
    // samples they multiply.
    let mut coefficients = [0i32; 32];
    let used = coefficients.get_mut(..order).unwrap_or_default();
    for c in used.iter_mut().rev() {
        // At most 15 bits.
        *c = r.read_signed(precision as u32)? as i32;
    }
    residual(r, out, order)?;
    let coefficients = coefficients.get(..order).unwrap_or_default();
    let range = Range::new(depth, r.position());
    predict::lpc(out, coefficients, shift as u32, depth, range)
}

/// The coded residual of a predictor of `order` (RFC 9639, 9.2.7), into `out` after the warm-up
/// samples.
fn residual<S: Sample>(r: &mut Bits, out: &mut [S], order: usize) -> Result<(), Error> {
    let (parameter_bits, escape) = match r.read(2)? {
        0 => (4, 15),
        1 => (5, 31),
        _ => {
            return Err(Error::Unsupported {
                at: r.position(),
                what: "a reserved residual coding method",
            });
        }
    };
    let partition_order = r.read(4)? as u32;
    let n = out.len();
    let per = n >> partition_order;
    if per << partition_order != n {
        return Err(invalid(r, "partitions that don't divide the block"));
    }
    // RFC 9639, 9.2.7 asks for partitions longer than the predictor order. ffmpeg's encoder
    // writes them as long as the order, leaving the first empty, and ffmpeg's and libFLAC's
    // decoders take that (docs/observations/flac-partitions.md); only shorter can't be decoded.
    if per < order {
        return Err(invalid(r, "a first partition shorter than the warm-up"));
    }
    let (_, mut rest) = split(r, out, order)?;
    for partition in 0..1usize << partition_order {
        // The first partition is short of the warm-up samples, and may hold none.
        let count = if partition == 0 { per - order } else { per };
        let (part, after) = rest.split_at_mut(count.min(rest.len()));
        let parameter = r.read(parameter_bits)? as u32;
        if parameter == escape {
            let bits = r.read(5)? as u32;
            for x in part.iter_mut() {
                *x = S::narrow(r.read_signed(bits)?);
            }
        } else {
            r.read_rice(parameter, part, S::narrow)?;
        }
        rest = after;
    }
    Ok(())
}

/// `out` split after `order` samples, if it has that many.
fn split<'a, S>(
    r: &Bits,
    out: &'a mut [S],
    order: usize,
) -> Result<(&'a mut [S], &'a mut [S]), Error> {
    out.split_at_mut_checked(order)
        .ok_or_else(|| invalid(r, "a predictor order larger than the block"))
}

fn invalid(r: &Bits, what: &'static str) -> Error {
    Error::Invalid {
        at: r.position(),
        what,
    }
}

#[cfg(test)]
mod tests;
