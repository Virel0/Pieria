//! Exponents (ETSI TS 102 366, 6.1): an absolute exponent, then differences of −2 to +2 coded
//! three to a 7-bit group, each difference shared by one, two or four bins as the strategy says.

use pieria_core::Error;

use crate::bits::Bits;

/// The largest exponent: a coefficient scaled by 2^−24 (6.1.1).
pub(crate) const MAX_EXPONENT: u8 = 24;

/// An exponent strategy (table 6.4): `None` reuses the exponents of the block before.
pub(crate) fn group_size(strategy: u8) -> Option<usize> {
    match strategy {
        1 => Some(1),
        2 => Some(2),
        3 => Some(4),
        _ => None,
    }
}

/// How many groups follow the absolute exponent of a full-bandwidth channel whose bins end at
/// `end` (6.1.3, `nchgrps`).
pub(crate) fn channel_groups(end: usize, size: usize) -> usize {
    match size {
        1 => (end - 1) / 3,
        2 => (end - 1 + 3) / 6,
        _ => (end - 1 + 9) / 12,
    }
}

/// Reads `groups` grouped differences from `r` and writes the exponents they make, starting
/// from `absolute`, into `out`, each repeated `size` times. An exponent outside 0 to 24, a group
/// past 124 or more exponents than `out` holds is invalid.
pub(crate) fn decode(
    r: &mut Bits<'_>,
    absolute: u8,
    groups: usize,
    size: usize,
    out: &mut [u8],
) -> Result<(), Error> {
    if groups * 3 * size > out.len() {
        return Err(invalid(r, "more exponents than a channel has bins"));
    }
    let mut exponent = i32::from(absolute);
    let mut slots = out.chunks_exact_mut(size);
    for _ in 0..groups {
        let code = r.read(7)?;
        if code > 124 {
            return Err(invalid(r, "an exponent group past 124"));
        }
        for diff in [code / 25, code % 25 / 5, code % 5] {
            exponent += diff as i32 - 2;
            let value = u8::try_from(exponent)
                .ok()
                .filter(|&e| e <= MAX_EXPONENT)
                .ok_or_else(|| invalid(r, "an exponent outside 0 to 24"))?;
            // A fill of the strategy's own size, which the compiler writes inline rather than
            // calling the C library's `memset` for one to four bytes.
            match slots.next() {
                Some([a]) => *a = value,
                Some([a, b]) => [*a, *b] = [value; 2],
                Some([a, b, c, d]) => [*a, *b, *c, *d] = [value; 4],
                Some(slot) => slot.fill(value),
                None => {}
            }
        }
    }
    Ok(())
}

fn invalid(r: &Bits<'_>, what: &'static str) -> Error {
    Error::Invalid { at: r.at(), what }
}

#[cfg(test)]
mod tests;
