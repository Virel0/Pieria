//! The boolean decoder (RFC 6386, 7): the arithmetic decoder every part of a frame after its tag
//! is read with.
//!
//! The specification shifts a bit at a time into `value`; here `value` holds up to 64 bits of the
//! data, those compared with the split in its top 8, so that the data is fetched several bytes at
//! once. Past the end of the data the bits are zeros.

/// By how many bits a range is shifted to be 128 or more, for processors that count leading zeros
/// slowly.
#[allow(
    clippy::indexing_slicing,
    reason = "worked out at compile time, where an index past the table stops the build"
)]
static SHIFTS: [u8; 256] = {
    let mut shifts = [0; 256];
    let mut range = 1;
    while range < 256 {
        shifts[range] = (range as u8).leading_zeros() as u8;
        range += 1;
    }
    shifts
};

/// The boolean decoder over one partition.
#[derive(Debug, Clone, Default)]
pub(crate) struct BoolDecoder<'a> {
    data: &'a [u8],
    /// The bits compared with the split in the top 8, those after them below.
    value: u64,
    range: u32,
    /// How many bits of `value` below the top 8 are data.
    bits: i32,
    /// Whether the data ran out.
    past: bool,
}

impl<'a> BoolDecoder<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        let mut d = Self {
            data,
            value: 0,
            range: 255,
            bits: -8,
            past: false,
        };
        d.fill();
        d
    }

    /// Where the decoder is in `whole`, the partition it was made for.
    pub(crate) fn mark(&self, whole: &[u8]) -> Mark {
        Mark {
            at: whole.len() - self.data.len(),
            value: self.value,
            range: self.range,
            bits: self.bits,
            past: self.past,
        }
    }

    /// The decoder of the partition `whole` where another was as `mark` was made.
    pub(crate) fn resume(whole: &'a [u8], mark: &Mark) -> Self {
        Self {
            data: whole.get(mark.at..).unwrap_or_default(),
            value: mark.value,
            range: mark.range,
            bits: mark.bits,
            past: mark.past,
        }
    }

    /// Shifts the range back to 128 or more, and as many bits in.
    #[inline(always)]
    fn renew(&mut self) {
        // A range is never past 8 bits.
        let range = self.range as u8;
        let shift = if cfg!(target_arch = "x86_64") {
            SHIFTS.get(usize::from(range)).copied().unwrap_or(0)
        } else {
            range.leading_zeros() as u8
        };
        self.range <<= shift;
        self.value <<= shift;
        self.bits -= i32::from(shift);
        if self.bits < 0 {
            // In a copy, so that the decoder itself can stay in registers.
            let mut filled = self.clone();
            filled.fill();
            *self = filled;
        }
    }

    /// Takes whole bytes of the data until `value` holds 56 bits at least.
    #[inline(never)]
    fn fill(&mut self) {
        if let Some(eight) = self.data.first_chunk::<8>() {
            // `bits + 8` of `value` are in use: the bytes that fit below them.
            let free = (56 - self.bits) & !7;
            let word = u64::from_be_bytes(*eight);
            self.value |= (word >> (64 - free)) << (56 - self.bits - free);
            self.bits += free;
            self.data = self.data.get((free / 8) as usize..).unwrap_or_default();
            return;
        }
        while self.bits < 0 {
            let Some((&byte, rest)) = self.data.split_first() else {
                // Zeros from here on; enough of them not to come back soon.
                self.past = true;
                self.bits += 1 << 20;
                return;
            };
            self.value |= u64::from(byte) << (48 - self.bits);
            self.bits += 8;
            self.data = rest;
        }
    }
}

/// Where a decoder is in its partition, apart from the partition's bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mark {
    at: usize,
    value: u64,
    range: u32,
    bits: i32,
    past: bool,
}

/// What the bits read next say, for a writer of test streams that chooses them; nothing to a
/// decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    /// A macroblock's modes.
    Modes,
    /// A part of a motion vector.
    Mv,
    /// Whether a block's coefficients end here.
    End,
    /// The rest of a coefficient.
    Token,
}

/// Where a frame's symbols come from: the boolean decoder, or in tests a writer that chooses each
/// bit and codes it.
pub(crate) trait Bits: Clone {
    /// A bool whose probability of being false is `p` in 256.
    fn read(&mut self, p: u8) -> bool;

    /// Whether a bool was read past the end of the data.
    fn overrun(&self) -> bool;

    /// Says what the bits read next are.
    #[inline(always)]
    fn about(&mut self, _what: What) {}

    /// A flag: a bool as likely true as false.
    #[inline]
    fn flag(&mut self) -> bool {
        self.read(128)
    }

    /// An unsigned number of `n` bits.
    #[inline]
    fn literal(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |x, _| (x << 1) | u32::from(self.read(128)))
    }

    /// A number of `n` bits and its sign after it.
    fn signed(&mut self, n: u32) -> i32 {
        let magnitude = self.literal(n) as i32;
        if self.flag() { -magnitude } else { magnitude }
    }

    /// A value of `tree` (8.1), each node's probability taken from `probs`. A branch is the place of
    /// the next node, or a leaf's value less than 1 negated.
    #[inline]
    fn tree(&mut self, tree: &[i8], probs: &[u8]) -> u8 {
        let mut n = 0usize;
        loop {
            let p = probs.get(n >> 1).copied().unwrap_or(128);
            let next = tree.get(n + usize::from(self.read(p))).copied();
            let next = next.unwrap_or(0);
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
        // `split` is 1 + (((range - 1) * p) >> 8), with the 1 and the `- p` in one number that
        // doesn't wait for the range.
        let p = u32::from(p);
        let split = (self.range * p + (256 - p)) >> 8;
        let high = u64::from(split) << 56;
        // Each way to its end by itself, so that what is read next needn't wait for the comparison
        // where the processor guesses its result.
        if self.value < high {
            self.range = split;
            self.renew();
            false
        } else {
            self.range -= split;
            self.value -= high;
            self.renew();
            true
        }
    }

    fn overrun(&self) -> bool {
        self.past
    }
}

#[cfg(test)]
pub(crate) mod tests;
