// Ported from Monkey's Audio, Copyright 2000-2027 Matthew T. Ashland, under the 3-clause BSD
// licence in this crate's LICENSE-MONKEYS-AUDIO.
//! The range coder a frame's numbers are coded with, and the two ways versions code a number
//! with it. A number is a multiple of a size the numbers before it suggest, and a remainder:
//! the multiple is a symbol with fixed odds, the remainder is stored as it is.

use pieria_core::Error;

/// Bytes are taken in while the range is no larger than this.
const BOTTOM: u32 = 1 << 23;
/// The symbol that says the multiple is written out.
const ESCAPE: u32 = 63;
/// The odds of a symbol, out of 65,536: symbol `s` runs from entry `s` to entry `s + 1`.
type Odds = [u32; 65];

/// The odds up to version 3.98.
const ODDS_OLD: Odds = odds([
    0, 14824, 28224, 39348, 47855, 53994, 58171, 60926, 62682, 63786, 64463, 64878, 65126, 65276,
    65365, 65419, 65450, 65469, 65480, 65487, 65491, 65493,
]);
/// The odds from version 3.99 on.
const ODDS_NEW: Odds = odds([
    0, 19578, 36160, 48417, 56323, 60899, 63265, 64435, 64971, 65232, 65351, 65416, 65447, 65466,
    65476, 65482, 65485, 65488, 65490, 65491, 65492, 65493,
]);
const FIRST_OLD: [u8; 4096] = first(&ODDS_OLD);
const FIRST_NEW: [u8; 4096] = first(&ODDS_NEW);

/// The odds that start with `start`; every later symbol has one chance.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; i runs over the arrays' own lengths"
)]
const fn odds(start: [u32; 22]) -> Odds {
    let mut all = [0; 65];
    let mut i = 0;
    while i < all.len() {
        all[i] = if i < start.len() {
            start[i]
        } else {
            start[start.len() - 1] + (i + 1 - start.len()) as u32
        };
        i += 1;
    }
    all
}

/// The first symbol each sixteen numbers in a row may be, to start looking from.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; the last odds, 65,536, stop the inner loop"
)]
const fn first(odds: &Odds) -> [u8; 4096] {
    let mut table = [0; 4096];
    let (mut i, mut symbol) = (0, 0);
    while i < table.len() {
        while odds[symbol + 1] <= (i as u32) << 4 {
            symbol += 1;
        }
        table[i] = symbol as u8;
        i += 1;
    }
    table
}

/// What a frame's data gives when it can't be right.
pub(crate) const DAMAGED: Error = Error::Invalid {
    at: 0,
    what: "damaged Monkey's Audio frame",
};

/// The range coder, reading a frame's bytes.
#[derive(Debug)]
pub(crate) struct Coder<'a> {
    data: &'a [u8],
    /// The next byte to take in. The coder is a bit behind: it takes the last bit of the byte
    /// before and seven of this one.
    at: usize,
    low: u32,
    range: u32,
}

impl<'a> Coder<'a> {
    /// A coder over `data`, a frame's bytes after its checksum and codes. The first byte is
    /// always zero.
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            at: 2,
            low: u32::from(data.get(1).copied().unwrap_or(0)) >> 1,
            range: 1 << 7,
        }
    }

    /// Whether the coder is well past the end of the data, where it takes in zeros. It may be a
    /// few bytes past it at the end of a good frame, as it reads ahead.
    pub(crate) fn overrun(&self) -> bool {
        self.at > self.data.len() + 8
    }

    #[inline(always)]
    fn normalise(&mut self) {
        while self.range <= BOTTOM {
            let two = self.data.get(self.at - 1..self.at + 1);
            let two = two
                .and_then(|t| t.first_chunk())
                .map_or(0, |t| u16::from_be_bytes(*t));
            self.at += 1;
            self.low = self.low << 8 | u32::from(two) >> 1 & 0xFF;
            self.range <<= 8;
        }
    }

    /// Splits the range in `1 << bits` and gives the part the data is in: a number of `bits`
    /// bits, at most 16.
    #[inline(always)]
    fn bits(&mut self, bits: u32) -> u32 {
        self.normalise();
        self.part_of(self.range >> bits)
    }

    /// Splits the range in `parts`, at most 65,536, and gives the part the data is in.
    #[inline(always)]
    fn part(&mut self, parts: u32) -> u32 {
        self.normalise();
        self.part_of(self.range / parts.max(1))
    }

    /// Takes the part of the range that the data is in, where each is `width` wide.
    #[inline(always)]
    fn part_of(&mut self, width: u32) -> u32 {
        // Never zero: the range is above 2^23 and split in 65,536 at most.
        self.range = width.max(1);
        let part = self.low / self.range;
        self.low -= part * self.range;
        part
    }

    /// The next symbol, by `odds`.
    #[inline(always)]
    fn symbol(&mut self, odds: &Odds, first: &[u8; 4096]) -> Result<u32, Error> {
        self.normalise();
        let width = self.range >> 16;
        let number = self.low / width.max(1);
        let mut symbol = first.get((number >> 4) as usize).copied().ok_or(DAMAGED)? as usize;
        let (from, to) = loop {
            let (Some(&from), Some(&to)) = (odds.get(symbol), odds.get(symbol + 1)) else {
                return Err(DAMAGED);
            };
            if number < to {
                break (from, to);
            }
            symbol += 1;
        };
        self.low -= width * from;
        self.range = width * (to - from);
        Ok(symbol as u32)
    }
}

/// A way of coding numbers, with what it remembers of a channel's numbers so far.
pub(crate) trait Code: Copy {
    /// What is remembered at the start of a frame.
    const START: Self;

    /// The channel's next number.
    fn number(&mut self, coder: &mut Coder<'_>) -> Result<i64, Error>;
}

/// The sum both ways start from: that of sixteen numbers of 1024 each.
const SUM: u32 = 16 << 10;

/// A sum of a channel's last numbers, each as far from zero as it was, older ones counting less
/// and less, moved on by `value`.
#[inline(always)]
fn moved_on(sum: u32, value: i64) -> u32 {
    sum.wrapping_add(((value + 1) / 2) as u32)
        .wrapping_sub(sum.wrapping_add(16) >> 5)
}

/// The signed number coded as `value`: odd ones are above zero.
#[inline(always)]
fn signed(value: i64) -> i64 {
    if value & 1 == 1 {
        (value >> 1) + 1
    } else {
        -(value >> 1)
    }
}

/// From version 3.99 on: the multiple is of a 32nd of the sum.
#[derive(Debug, Clone, Copy)]
pub(crate) struct New {
    sum: u32,
}

impl Code for New {
    const START: Self = Self { sum: SUM };

    #[inline(always)]
    fn number(&mut self, coder: &mut Coder<'_>) -> Result<i64, Error> {
        let mut size = (self.sum / 32).max(1);
        let mut multiple = coder.symbol(&ODDS_NEW, &FIRST_NEW)?;
        if multiple == ESCAPE {
            (multiple, size) = Self::written_out(coder, size)?;
        }
        let rest = if size < 1 << 16 {
            coder.part(size)
        } else {
            // Too many parts for the range, so the remainder is in two halves.
            let shift = 16 - size.leading_zeros();
            let high = coder.part((size >> shift) + 1);
            let low = coder.part(1 << shift);
            high.wrapping_shl(shift).wrapping_add(low)
        };
        let value = i64::from(rest) + i64::from(multiple) * i64::from(size);
        self.sum = moved_on(self.sum, value);
        Ok(signed(value))
    }
}

impl New {
    /// The multiple after the escape symbol, in 32 bits, and what it's of. A multiple of 1 says
    /// that it's of 32,768 instead, and that another follows.
    #[cold]
    fn written_out(coder: &mut Coder<'_>, mut size: u32) -> Result<(u32, u32), Error> {
        loop {
            let high = coder.bits(16);
            let multiple = high << 16 | coder.bits(16);
            if multiple != 1 {
                return Ok((multiple, size));
            }
            size = 1 << 15;
            if coder.overrun() {
                return Err(DAMAGED);
            }
        }
    }
}

/// Up to version 3.98: the multiple is of a power of two that follows the sum.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Old {
    /// The power, plus one.
    k: u32,
    sum: u32,
}

impl Old {
    /// The most `k` gets to.
    const MOST: u32 = 27;
}

impl Code for Old {
    const START: Self = Self { k: 10, sum: SUM };

    #[inline(always)]
    fn number(&mut self, coder: &mut Coder<'_>) -> Result<i64, Error> {
        let mut multiple = coder.symbol(&ODDS_OLD, &FIRST_OLD)?;
        let mut bits = self.k.saturating_sub(1);
        if multiple == ESCAPE {
            multiple = 0;
            bits = coder.bits(5);
            if bits > 31 {
                return Err(DAMAGED);
            }
        }
        let rest = if bits <= 16 {
            i64::from(coder.bits(bits))
        } else {
            i64::from(coder.bits(16)) | i64::from(coder.bits(bits - 16)) << 16
        };
        let value = rest + (i64::from(multiple) << bits);
        self.sum = moved_on(self.sum, value);
        // The power goes up where the sum reaches 32 times it, and down where it's below 16.
        let least = |k: u32| if k == 0 { 0 } else { 16u32 << k };
        if self.sum < least(self.k) {
            self.k -= 1;
        } else if self.k < Self::MOST && self.sum >= least(self.k + 1) {
            self.k += 1;
        }
        Ok(signed(value))
    }
}

#[cfg(test)]
mod tests;
