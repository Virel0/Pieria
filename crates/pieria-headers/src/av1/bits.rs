//! The descriptors of the AV1 specification's syntax tables (4.10): `f(n)` as the width the
//! value needs, `uvlc()`, `le(n)`, `su(n)` and `ns(n)`, and the range checks a decoder makes and
//! a probe doesn't.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::invalid;

/// Whether values are checked against the ranges the specification gives them: a decoder
/// checks, a probe reports what it can of a header a decoder would refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ranges {
    Checked,
    Unchecked,
}

impl Ranges {
    /// Refuses with `what` unless `ok`, when checking.
    pub(super) fn check(self, ok: bool, what: &'static str) -> Result<(), Error> {
        if ok || self == Ranges::Unchecked {
            Ok(())
        } else {
            Err(invalid(what))
        }
    }
}

/// `f(n)` for `n` up to 8.
pub(super) fn f8(r: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    Ok(u8::try_from(r.read_bits(n.min(8))?).unwrap_or(u8::MAX))
}

/// `f(n)` for `n` up to 16.
pub(super) fn f16(r: &mut BitReader<'_>, n: u32) -> Result<u16, Error> {
    Ok(u16::try_from(r.read_bits(n.min(16))?).unwrap_or(u16::MAX))
}

/// `f(n)` for `n` up to 32.
pub(super) fn f32(r: &mut BitReader<'_>, n: u32) -> Result<u32, Error> {
    Ok(u32::try_from(r.read_bits(n.min(32))?).unwrap_or(u32::MAX))
}

/// `uvlc()` (4.10.3): 2^32 - 1 for 32 leading zeros or more.
pub(super) fn uvlc(r: &mut BitReader<'_>) -> Result<u32, Error> {
    let mut leading_zeros = 0u32;
    while !r.read_bit()? {
        leading_zeros = leading_zeros.saturating_add(1);
    }
    if leading_zeros >= 32 {
        return Ok(u32::MAX);
    }
    let value = r.read_bits(leading_zeros)?;
    let total = value + (1u64 << leading_zeros) - 1;
    Ok(u32::try_from(total).unwrap_or(u32::MAX))
}

/// `le(n)` (4.10.4): `n` bytes, the first the least significant.
pub(super) fn le(r: &mut BitReader<'_>, n: u32) -> Result<u32, Error> {
    let mut t = 0u32;
    for i in 0..n.min(4) {
        t |= f32(r, 8)? << (8 * i);
    }
    Ok(t)
}

/// `su(n)` (4.10.6): an `n`-bit two's complement number, `n` up to 32.
pub(super) fn su(r: &mut BitReader<'_>, n: u32) -> Result<i32, Error> {
    let n = n.clamp(1, 32);
    let value = i64::try_from(r.read_bits(n)?).unwrap_or(0);
    let sign = 1i64 << (n - 1);
    let signed = if value & sign != 0 {
        value - 2 * sign
    } else {
        value
    };
    i32::try_from(signed).map_err(|_| invalid("a signed field wider than it can be"))
}

/// `ns(n)` (4.10.7): a number below `n`, coded in fewer bits where the range allows; 0 when `n`
/// is 0 or 1, which leaves only one value.
pub(super) fn ns(r: &mut BitReader<'_>, n: u32) -> Result<u32, Error> {
    if n <= 1 {
        return Ok(0);
    }
    let w = u32::BITS - n.leading_zeros();
    let m = (1u64 << w) - u64::from(n);
    let v = r.read_bits(w - 1)?;
    if v < m {
        return Ok(u32::try_from(v).unwrap_or(u32::MAX));
    }
    let extra = u64::from(r.read_bit()?);
    Ok(u32::try_from((v << 1) - m + extra).unwrap_or(u32::MAX))
}
