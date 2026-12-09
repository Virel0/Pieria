//! The descriptors of the AV1 specification's syntax tables (4.10): `f(n)` as the width the
//! value needs and `uvlc()`, and the range checks a decoder makes and a probe doesn't.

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
