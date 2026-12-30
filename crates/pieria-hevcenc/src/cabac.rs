//! The arithmetic coder (ITU-T H.265, 9.3.4.3 read the other way round, as 9.3.5 of earlier
//! editions gives it), and a counter of the bits its bins would take.

use crate::tables::contexts::CONTEXTS;
use crate::tables::engine::{COST, NEXT_LPS, RANGE_LPS};

/// A slice's context variables: each a state's index, then the likelier bin as the lowest bit.
pub(crate) type Contexts = [u8; CONTEXTS];

/// One bit in the units bins are costed in.
pub(crate) const BIT: u64 = 32768;

/// Where bins go: into a stream, or into a count of their bits.
pub(crate) trait Bins {
    /// Whether bins are only counted: those with different context variables may come in any
    /// order then, and those of even chances may have any value.
    const COUNTS: bool = false;

    /// A bin with context variable `at`.
    fn decision(&mut self, at: usize, bin: bool);
    /// The low `n` bits of `bins` as bins with context variable `at`, highest first.
    #[inline(always)]
    fn decisions(&mut self, at: usize, bins: u32, n: u32) {
        for k in (0..n).rev() {
            self.decision(at, bins >> k & 1 != 0);
        }
    }
    /// A bin of even chances.
    fn bypass(&mut self, bin: bool);
    /// The low `n` bits of `value` as bins of even chances, highest first; `n` up to 16.
    fn bypass_bits(&mut self, value: u32, n: u32);
}

/// A state after a bin: (`lps` range, state if the bin was the likelier, state if not).
#[inline(always)]
fn step(state: u8, range: u32) -> (u32, u8, u8) {
    let (s, mps) = (usize::from(state >> 1), state & 1);
    let lps = RANGE_LPS
        .get(s)
        .and_then(|row| row.get((range >> 6 & 3) as usize))
        .map_or(2, |&r| u32::from(r));
    let down = NEXT_LPS.get(s).copied().unwrap_or(0);
    let least = down << 1 | if s == 0 { 1 - mps } else { mps };
    let most = (if s < 62 { s as u8 + 1 } else { s as u8 }) << 1 | mps;
    (lps, most, least)
}

/// The coder. `low` holds the register of 10 bits and, above it, the bits that left it and
/// aren't written yet: a carry goes up through them by itself, and past them into the bytes
/// written.
#[derive(Debug, Clone)]
pub(crate) struct Coder {
    low: u64,
    range: u32,
    /// How many bits above the register wait; -1 before the first, which is never written.
    waiting: i32,
    /// The context variables.
    pub(crate) contexts: Contexts,
    out: Vec<u8>,
}

impl Coder {
    /// A coder starting with `contexts`.
    pub(crate) fn new(contexts: Contexts) -> Self {
        Self {
            low: 0,
            range: 510,
            waiting: -1,
            contexts,
            out: Vec::new(),
        }
    }

    /// Adds a carry out of the waiting bits to the bytes written.
    fn carry(&mut self) {
        let top = 10 + self.waiting.max(0) as u32;
        if self.low >> top == 0 {
            return;
        }
        self.low &= (1 << top) - 1;
        for byte in self.out.iter_mut().rev() {
            *byte = byte.wrapping_add(1);
            if *byte != 0 {
                break;
            }
        }
    }

    /// Moves the register up by `n` bits and adds `more` to it, and writes whole bytes once
    /// four wait.
    #[inline(always)]
    fn shift(&mut self, n: u32, more: u64) {
        self.low = (self.low << n) + more;
        self.waiting += n as i32;
        if self.waiting >= 32 {
            self.carry();
            while self.waiting >= 8 {
                self.waiting -= 8;
                let at = 10 + self.waiting as u32;
                self.out.push((self.low >> at) as u8);
                self.low &= (1 << at) - 1;
            }
        }
    }

    /// Codes a bin before termination: the last of a row of coding tree blocks ends with a 1,
    /// after which the coder is flushed, its last bit a one, and zeros fill the byte (9.3.2.5).
    /// The bytes written come back, and the coder starts again with its contexts.
    pub(crate) fn terminate(&mut self, bin: bool) -> Option<Vec<u8>> {
        self.range -= 2;
        if !bin {
            if self.range < 256 {
                self.range <<= 1;
                self.shift(1, 0);
            }
            return None;
        }
        self.low += u64::from(self.range);
        self.shift(7, 0);
        self.carry();
        // The register's top three bits go out too, the last of them as a one.
        let mut bits = self.waiting.max(0) as u32 + 3;
        let value = (self.low | 0x80) >> 7;
        while bits >= 8 {
            bits -= 8;
            self.out.push((value >> bits) as u8);
        }
        if bits > 0 {
            self.out.push((value << (8 - bits)) as u8);
        }
        (self.low, self.range, self.waiting) = (0, 510, -1);
        Some(std::mem::take(&mut self.out))
    }
}

impl Bins for Coder {
    #[inline(always)]
    fn decision(&mut self, at: usize, bin: bool) {
        debug_assert!(at < CONTEXTS, "a context past the last: {at}");
        let Some(state) = self.contexts.get_mut(at) else {
            return;
        };
        let (lps, most, least) = step(*state, self.range);
        self.range -= lps;
        if bin != (*state & 1 == 1) {
            self.low += u64::from(self.range);
            self.range = lps;
            *state = least;
        } else {
            *state = most;
        }
        let n = (self.range.leading_zeros()).saturating_sub(23);
        self.range <<= n;
        self.shift(n, 0);
    }

    #[inline(always)]
    fn bypass(&mut self, bin: bool) {
        self.shift(1, if bin { u64::from(self.range) } else { 0 });
    }

    #[inline(always)]
    fn bypass_bits(&mut self, value: u32, n: u32) {
        debug_assert!(n <= 16 && value >> n == 0, "{n} bits of {value}");
        self.shift(n, u64::from(self.range) * u64::from(value));
    }
}

/// What a bin does to a counter, by its context variable and its value: what it costs in
/// [`BIT`]s, shifted up by 8, and the variable after it.
const COUNTED: [[u32; 2]; 128] = counted();

#[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
const fn counted() -> [[u32; 2]; 128] {
    let mut out = [[0; 2]; 128];
    let mut state = 0;
    while state < 128 {
        let (s, mps) = (state >> 1, state & 1);
        let down = (NEXT_LPS[s] as usize) << 1 | if s == 0 { 1 - mps } else { mps };
        let up = (if s < 62 { s + 1 } else { s }) << 1 | mps;
        out[state][mps] = COST[s][0] << 8 | up as u32;
        out[state][1 - mps] = COST[s][1] << 8 | down as u32;
        state += 1;
    }
    out
}

/// The same of up to four bins with one context variable in a row, those of the state's likelier
/// bin zeros: by the state, then by the bins below a one that says how many there are. The
/// variable after them has the likelier bin as it differs from the one before.
static COUNTED_TOGETHER: [[u32; 32]; 64] = counted_together();

#[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
const fn counted_together() -> [[u32; 32]; 64] {
    let mut out = [[0; 32]; 64];
    let mut state = 0;
    while state < 64 {
        let mut bins = 1;
        while bins < 32usize {
            let mut left = bins.ilog2();
            let (mut bits, mut now) = (0, state << 1);
            while left > 0 {
                left -= 1;
                let step = COUNTED[now][bins >> left & 1];
                bits += step >> 8;
                now = (step & 255) as usize;
            }
            out[state][bins] = bits << 8 | now as u32;
            bins += 1;
        }
        state += 1;
    }
    out
}

/// Counts the bits that bins would take, by what each costs in its context's state, which it
/// moves on as the coder would.
#[derive(Debug, Clone)]
pub(crate) struct Counter {
    /// The context variables.
    pub(crate) contexts: Contexts,
    /// The bits so far, in [`BIT`]s.
    pub(crate) bits: u64,
}

impl Counter {
    /// A counter starting with `contexts` at no bits.
    pub(crate) fn new(contexts: Contexts) -> Self {
        Self { contexts, bits: 0 }
    }
}

impl Bins for Counter {
    const COUNTS: bool = true;

    #[inline(always)]
    fn decision(&mut self, at: usize, bin: bool) {
        let Some(state) = self.contexts.get_mut(at) else {
            return;
        };
        static STEPS: [[u32; 2]; 128] = COUNTED;
        let bins = STEPS.get(usize::from(*state)).copied();
        let [zero, one] = bins.unwrap_or_default();
        let after = if bin { one } else { zero };
        self.bits += u64::from(after >> 8);
        *state = after as u8;
    }

    #[inline(always)]
    fn decisions(&mut self, at: usize, bins: u32, n: u32) {
        let Some(state) = self.contexts.get_mut(at) else {
            return;
        };
        let (mut now, mut left) = (u32::from(*state), n);
        while left > 0 {
            let count = left.min(4);
            left -= count;
            // The bins that aren't the likelier one.
            let likelier = now & 1;
            let part = (bins >> left ^ likelier.wrapping_neg()) & ((1 << count) - 1) | 1 << count;
            let steps = COUNTED_TOGETHER.get((now >> 1) as usize);
            let after = steps.and_then(|s| s.get(part as usize)).copied();
            let after = after.unwrap_or_default();
            self.bits += u64::from(after >> 8);
            now = after & 255 ^ likelier;
        }
        *state = now as u8;
    }

    #[inline(always)]
    fn bypass(&mut self, _bin: bool) {
        self.bits += BIT;
    }

    #[inline(always)]
    fn bypass_bits(&mut self, _value: u32, n: u32) {
        self.bits += BIT * u64::from(n);
    }
}

/// A row's bins, kept until its stream can be written: what comes first in a coding tree
/// block's part, its sample adaptive offsets, is chosen after its samples are deblocked.
#[derive(Debug, Clone, Default)]
pub(crate) struct Kept {
    /// A bin with a context variable as twice its place plus the bin; bins of even chances, up
    /// to [`Kept::MOST`] of them, as [`Kept::EVEN`], their count and their value.
    bins: Vec<u16>,
    /// Where each coding tree block's end.
    ends: Vec<usize>,
}

impl Kept {
    const EVEN: u16 = 1 << 15;
    const MOST: u32 = 11;

    /// Ends a coding tree block.
    pub(crate) fn end(&mut self) {
        self.ends.push(self.bins.len());
    }

    /// Gives coding tree block `column`'s bins to `to`.
    pub(crate) fn give<B: Bins>(&self, column: usize, to: &mut B) {
        let end = |c: Option<usize>| c.and_then(|c| self.ends.get(c)).copied().unwrap_or(0);
        let range = end(column.checked_sub(1))..end(Some(column));
        for &bin in self.bins.get(range).unwrap_or_default() {
            if bin & Self::EVEN == 0 {
                to.decision(usize::from(bin >> 1), bin & 1 != 0);
            } else {
                let count = u32::from(bin >> Self::MOST & 15);
                to.bypass_bits(u32::from(bin) & ((1 << Self::MOST) - 1), count);
            }
        }
    }
}

impl Bins for Kept {
    #[inline(always)]
    fn decision(&mut self, at: usize, bin: bool) {
        self.bins.push((at as u16) << 1 | u16::from(bin));
    }

    #[inline(always)]
    fn bypass(&mut self, bin: bool) {
        self.bypass_bits(u32::from(bin), 1);
    }

    #[inline(always)]
    fn bypass_bits(&mut self, value: u32, n: u32) {
        let mut left = n;
        while left > 0 {
            let count = left.min(Self::MOST);
            left -= count;
            let part = value >> left & ((1 << count) - 1);
            self.bins
                .push(Self::EVEN | (count as u16) << Self::MOST | part as u16);
        }
    }
}

#[cfg(test)]
mod tests;
