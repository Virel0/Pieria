//! The boolean decoder (9.2): the arithmetic decoder every part of a frame after its
//! uncompressed header is read with.
//!
//! The specification reads a bit at a time into `BoolValue`; here `value` holds up to 64 bits
//! of the data, the specification's `BoolValue` in its top 8, so that the data is fetched 6
//! or 7 bytes at once. Past the end of the data the bits are zeros, as 9.2.2 says, and
//! [`BoolDecoder::overrun`] tells that it happened.

use pieria_core::Error;

use crate::util::at;

/// How far each range is shifted up to reach 128 again: its leading zeros as a byte.
static SHIFTS: [u8; 256] = shifts();

#[expect(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; `range` stays below the table's size"
)]
const fn shifts() -> [u8; 256] {
    let mut out = [0; 256];
    let mut range = 0;
    while range < 256 {
        out[range] = (range as u8).leading_zeros() as u8;
        range += 1;
    }
    out
}

/// The boolean decoder over one compressed header or tile.
#[derive(Debug, Clone)]
pub(crate) struct BoolDecoder<'a> {
    data: &'a [u8],
    /// `BoolValue` in the top 8 bits, the bits after it below.
    value: u64,
    /// `BoolRange`.
    range: u32,
    /// How many bits of `value` below the top 8 are data.
    bits: i32,
    /// Whether the data ran out.
    past: bool,
}

impl<'a> BoolDecoder<'a> {
    /// `init_bool( sz )` over all of `data` (9.2.1); refused where `data` is empty or its
    /// marker bit is set.
    pub(crate) fn new(data: &'a [u8]) -> Result<Self, Error> {
        if data.is_empty() {
            return Err(Error::Invalid {
                at: 0,
                what: "an empty VP9 boolean coded part",
            });
        }
        let mut d = Self {
            data,
            value: 0,
            range: 255,
            bits: -8,
            past: false,
        };
        d.fill();
        if d.read(128) {
            return Err(Error::Invalid {
                at: 0,
                what: "a VP9 boolean decoder's marker bit set",
            });
        }
        Ok(d)
    }

    /// Whether what was read ran past the data.
    pub(crate) fn is_past(&self) -> bool {
        self.overrun()
    }

    /// Takes whole bytes of the data until `value` holds 56 bits at least.
    #[inline(always)]
    fn fill(&mut self) {
        let filled = filled(self.data, self.value, self.bits);
        (self.data, self.value, self.bits) = (filled.data, filled.value, filled.bits);
        self.past |= filled.past;
    }
}

/// What [`BoolDecoder::fill`] makes of a decoder.
struct Filled<'a> {
    data: &'a [u8],
    value: u64,
    bits: i32,
    past: bool,
}

/// `value` with whole bytes of `data` below the `bits` it holds. A function of its own that
/// takes the decoder's state apart and gives it back: a loop that reads can then keep the state
/// in registers, which one that hands out the decoder's address can't, and hold one call for
/// each place it reads at.
#[cold]
#[inline(never)]
fn filled(data: &[u8], mut value: u64, mut bits: i32) -> Filled<'_> {
    let mut past = false;
    let mut left = data;
    if let Some((eight, _)) = data.split_first_chunk::<8>() {
        // `bits + 8` of `value` are in use: the bytes that fit below them.
        let free = (56 - bits) & !7;
        let word = u64::from_be_bytes(*eight);
        value |= (word >> (64 - free)) << (56 - bits - free);
        bits += free;
        left = data.get((free / 8) as usize..).unwrap_or_default();
    }
    while bits < 0 {
        let Some((&byte, rest)) = left.split_first() else {
            // Zeros from here on; enough of them not to come back soon.
            past = true;
            bits += 1 << 20;
            break;
        };
        value |= u64::from(byte) << (48 - bits);
        bits += 8;
        left = rest;
    }
    Filled {
        data: left,
        value,
        bits,
        past,
    }
}

/// What the bits read next say, for a writer of test streams that chooses them; nothing to a
/// decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    /// The partition of a block of this size.
    Partition(usize),
    /// A motion vector's joint and components.
    Mv,
    /// A transform block's coefficients.
    Tokens,
    /// A probability's change.
    Delta,
    /// Anything else.
    Other,
}

/// Where a frame's symbols come from: the boolean decoder, or in tests a writer that chooses
/// each bit and codes it.
pub(crate) trait Bits: Clone {
    /// `read_bool( p )` (9.2.2).
    fn read(&mut self, p: u8) -> bool;

    /// Whether a symbol was read past the end of the data.
    fn overrun(&self) -> bool;

    /// Says what the bits read next are.
    #[inline(always)]
    fn about(&mut self, _what: What) {}

    /// `read_literal( n )` (9.2.4).
    #[inline]
    fn literal(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |x, _| (x << 1) | u32::from(self.read(128)))
    }

    /// A value of `tree` (9.3.3), each node's probability taken from `probs`.
    #[inline]
    fn tree(&mut self, tree: &[i8], probs: &[u8]) -> u8 {
        let mut n = 0usize;
        loop {
            let p = probs.get(n >> 1).copied().unwrap_or(128);
            let next = tree
                .get(n + usize::from(self.read(p)))
                .copied()
                .unwrap_or(0);
            if next <= 0 {
                return next.unsigned_abs();
            }
            n = next as usize;
        }
    }
}

impl Bits for BoolDecoder<'_> {
    #[inline(always)]
    fn read(&mut self, p: u8) -> bool {
        // Each read waits for the range the one before left, so the way from range to
        // range is kept short. `split` is 1 + (((range - 1) * p) >> 8), with the 1 and the
        // `- p` in one number that doesn't wait for the range; it is compared with the top
        // of `value`, which is `BoolValue`; and a range is never past 8 bits, so its
        // leading zeros as a byte are the shift.
        let p = u32::from(p);
        let split = (self.range * p + (256 - p)) >> 8;
        let bit = (self.value >> 56) as u32 >= split;
        let (range, taken) = if bit {
            (self.range - split, u64::from(split) << 56)
        } else {
            (split, 0)
        };
        let shift = u32::from(at(&SHIFTS, usize::from(range as u8)));
        self.range = range << shift;
        self.value = (self.value - taken) << shift;
        self.bits -= shift as i32;
        if self.bits < 0 {
            self.fill();
        }
        bit
    }

    fn overrun(&self) -> bool {
        self.past
    }
}

#[cfg(test)]
mod tests;
