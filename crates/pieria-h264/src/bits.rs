//! A bit reader over a slice's RBSP, most significant bit first, with the Exp-Golomb codes of
//! clause 9.1. A peek loads the eight bytes at the bit position and shifts the field out; past
//! the data's end the load is zeros, so a peek never fails, and [`Bits::overrun`] tells
//! afterwards whether a read went past the end.

/// The eight bytes of `data` from byte `at`, zeros past the end.
#[inline]
fn load(data: &[u8], at: usize) -> u64 {
    if let Some(bytes) = data.get(at..).and_then(<[u8]>::first_chunk::<8>) {
        return u64::from_be_bytes(*bytes);
    }
    load_tail(data, at)
}

/// [`load`] within eight bytes of the end, apart from the loads before it so that they take
/// fewer instructions and registers.
#[cold]
#[inline(never)]
fn load_tail(data: &[u8], at: usize) -> u64 {
    let tail = data.get(at..).unwrap_or_default();
    tail.iter()
        .take(8)
        .enumerate()
        .fold(0, |word, (i, &b)| word | u64::from(b) << (56 - 8 * i))
}

/// Reads a slice's data most significant bit first.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// Bits read so far.
    pos: usize,
    /// Where the RBSP's stop bit is, in bits: the data before it is the syntax.
    end: usize,
}

impl<'a> Bits<'a> {
    /// A reader at bit `pos` of `data`, an RBSP ending in its trailing bits.
    pub(crate) fn new(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos,
            end: stop_bit(data),
        }
    }

    /// Whether reads went past the data's end. The arithmetic decoder reads its last bits as
    /// far as the stop bit and may hold them before the slice's last bin, so it is held to the
    /// data, not to the stop bit.
    #[cfg(test)]
    pub(crate) fn past_data(&self) -> bool {
        self.past_data_behind(0)
    }

    /// Whether reads went past the data's end but for the last `ahead` bits read, which a
    /// reader read ahead of what it took.
    #[inline]
    pub(crate) fn past_data_behind(&self, ahead: u32) -> bool {
        // The stop bit is within the data.
        self.pos > self.end
            && self.pos.saturating_sub(ahead as usize) > self.data.len().saturating_mul(8)
    }

    /// The bits read so far.
    #[cfg(test)]
    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    /// Moves back over the last `n` bits read.
    pub(crate) fn back(&mut self, n: u32) {
        self.pos = self.pos.saturating_sub(n as usize);
    }

    /// Whether reads went past the RBSP's stop bit.
    pub(crate) fn overrun(&self) -> bool {
        self.pos > self.end
    }

    /// `more_rbsp_data()` (7.2): whether the syntax goes on before the stop bit.
    pub(crate) fn more_data(&self) -> bool {
        self.pos < self.end
    }

    /// Moves to the next byte boundary.
    pub(crate) fn align(&mut self) {
        self.pos = self.pos.saturating_add(7) & !7;
    }

    /// The next 32 bits, without moving past them; zeros past the end.
    #[inline]
    pub(crate) fn peek32(&self) -> u32 {
        let word = load(self.data, self.pos / 8) << (self.pos % 8);
        (word >> 32) as u32
    }

    /// Moves past `n` bits, even past the end (see [`Bits::overrun`]).
    #[inline]
    pub(crate) fn skip(&mut self, n: u32) {
        self.pos = self.pos.saturating_add(n as usize);
    }

    /// Reads `n` bits, 0 to 32.
    #[inline]
    pub(crate) fn read(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.peek32() >> (32 - n.min(32));
        self.skip(n);
        v
    }

    /// Reads one bit.
    #[inline]
    pub(crate) fn bit(&mut self) -> bool {
        self.read(1) == 1
    }

    /// `ue(v)` (9.1), up to 31 leading zeros; longer codes read as `u32::MAX`, which every
    /// caller refuses as out of range.
    #[inline]
    pub(crate) fn ue(&mut self) -> u32 {
        let zeros = self.peek32().leading_zeros();
        if zeros > 15 {
            return self.long_ue();
        }
        let v = self.read(2 * zeros + 1);
        v - 1
    }

    /// An Exp-Golomb code too long for one peek.
    fn long_ue(&mut self) -> u32 {
        let mut zeros = 0;
        while !self.bit() {
            zeros += 1;
            if zeros > 31 || self.overrun() {
                return u32::MAX;
            }
        }
        let rest = self.read(zeros);
        ((1u64 << zeros) - 1 + u64::from(rest))
            .try_into()
            .unwrap_or(u32::MAX)
    }

    /// `se(v)` (9.1.1).
    #[inline]
    pub(crate) fn se(&mut self) -> i32 {
        let k = self.ue();
        let magnitude = i32::try_from(k.div_ceil(2)).unwrap_or(i32::MAX);
        if k % 2 == 1 { magnitude } else { -magnitude }
    }
}

/// What a code is looked up from: the next bits of a reader, and its moving past the code.
pub(crate) trait Peek {
    /// The next 32 bits, without moving past them; zeros past the end.
    fn peek32(&self) -> u32;
    /// Moves past `n` bits, 32 at most.
    fn skip(&mut self, n: u32);
}

impl Peek for Bits<'_> {
    #[inline]
    fn peek32(&self) -> u32 {
        Bits::peek32(self)
    }

    #[inline]
    fn skip(&mut self, n: u32) {
        Bits::skip(self, n);
    }
}

impl Peek for Ahead<'_> {
    #[inline]
    fn peek32(&self) -> u32 {
        Ahead::peek32(self)
    }

    #[inline]
    fn skip(&mut self, n: u32) {
        Ahead::skip(self, n);
    }
}

/// A run of short codes read from a [`Bits`] with the bits ahead of its position held in a
/// register, so that a code costs a shift where each of the reader's own peeks loads the bytes
/// at its position: a residual block's codes are read through one of these, and the reader
/// is moved to where it ends ([`Ahead::end`]). Past the data's end the bits are zeros, as the
/// reader's are.
#[derive(Debug)]
pub(crate) struct Ahead<'a> {
    data: &'a [u8],
    /// Where the bits held end, in bits read as [`Bits`] counts them: the position is `held`
    /// before it, so passing bits moves no count but `held`'s.
    end: usize,
    /// The bits from the position on, the next one highest; at least 32 of them are the data's.
    word: u64,
    /// How many of `word`'s bits are the data's.
    held: u32,
}

impl<'a> Ahead<'a> {
    /// The bits from where `bits` is.
    #[inline]
    pub(crate) fn new(bits: &Bits<'a>) -> Self {
        let mut ahead = Self {
            data: bits.data,
            end: bits.pos,
            word: 0,
            held: 0,
        };
        ahead.fill();
        ahead
    }

    /// Loads the eight bytes at the position: 57 bits or more from it on.
    #[inline]
    fn fill(&mut self) {
        let pos = self.end.wrapping_sub(self.held as usize);
        let within = (pos % 8) as u32;
        self.word = load(self.data, pos / 8) << within;
        self.held = 64 - within;
        self.end = pos.wrapping_add(self.held as usize);
    }

    /// The next 32 bits, without moving past them; zeros past the end.
    #[inline]
    pub(crate) fn peek32(&self) -> u32 {
        (self.word >> 32) as u32
    }

    /// Moves past `n` bits, 32 at most, as every code and field of a residual block is: the
    /// 32 or more bits held cover it, so nothing is checked. A larger `n`, which no caller
    /// gives, would read wrong bits after it and nothing else.
    #[inline]
    pub(crate) fn skip(&mut self, n: u32) {
        self.word = self.word.wrapping_shl(n);
        self.held = self.held.wrapping_sub(n);
        if self.held < 32 {
            self.fill();
        }
    }

    /// Reads `n` bits, 0 to 32.
    #[inline]
    pub(crate) fn read(&mut self, n: u32) -> u32 {
        // The bits as the low ones of 64, so that a field of no bits is 0 with no test.
        let v = u64::from(self.peek32()).wrapping_shr(32u32.wrapping_sub(n)) as u32;
        self.skip(n);
        v
    }

    /// Reads one bit.
    #[inline]
    pub(crate) fn bit(&mut self) -> bool {
        self.read(1) == 1
    }

    /// Moves `bits` to where this has read to.
    #[inline]
    pub(crate) fn end(self, bits: &mut Bits<'a>) {
        bits.pos = self.end.wrapping_sub(self.held as usize);
    }
}

/// Where the RBSP's stop bit is, in bits from its start: the last bit set, trailing zero bytes
/// (`cabac_zero_word`s and stuffing) passed over. Data with no bit set has none: 0.
fn stop_bit(data: &[u8]) -> usize {
    let Some(last) = data.iter().rposition(|&b| b != 0) else {
        return 0;
    };
    let byte = data.get(last).copied().unwrap_or(0);
    last * 8 + 7 - byte.trailing_zeros() as usize
}

#[cfg(test)]
mod tests;
