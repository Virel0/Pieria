//! Decoding H.262's variable length codes (Annex B) with lookup tables built from the codes as
//! the specification prints them. Every code is a run of zeros, a one and a suffix, or zeros
//! alone; a table groups the codes by their leading zeros and indexes each group by the bits
//! after the one, as many as that group's longest code has. A code of zeros alone (`00` in
//! Tables B.12 and B.13) takes every window that starts with at least that many zeros, which
//! no other code can, as the codes are prefix-free.

use crate::bits::Bits;

/// The longest code any table holds, in bits.
pub(crate) const MAX_LEN: u32 = 16;

/// How many leading bits the table of short codes is indexed by.
const SHORT: u32 = 10;

/// One group of codes: those with the same number of leading zeros.
#[derive(Debug, Clone, Copy, Default)]
struct Group {
    /// Where its entries start.
    start: u16,
    /// How many bits after the leading one index it.
    bits: u8,
}

/// A code's value and length, or a length of 0 where no code matches.
#[derive(Debug, Clone, Copy, Default)]
struct Entry<T> {
    value: T,
    len: u8,
}

/// A code table: the values of a set of prefix-free codes of at most [`MAX_LEN`] bits.
#[derive(Debug, Clone)]
pub(crate) struct Vlc<T> {
    groups: [Group; MAX_LEN as usize],
    entries: Vec<Entry<T>>,
    /// The code of zeros alone, if the table has one.
    zeros: Option<Entry<T>>,
    /// For each value of the next [`SHORT`] bits, the code they hold whole, if they hold one:
    /// most codes read are that short, and one lookup finds them.
    short: Vec<Entry<T>>,
}

/// A code's bits, from its printed form: `0` and `1`, with spaces ignored.
fn parse(code: &str) -> (u32, u32) {
    code.bytes()
        .filter(|b| *b == b'0' || *b == b'1')
        .fold((0, 0), |(v, n), b| ((v << 1) | u32::from(b == b'1'), n + 1))
}

impl<T: Copy + Default> Vlc<T> {
    /// A table of `codes`, each written as the specification prints it (`"0000 0101 01"`).
    /// The codes must be prefix-free and at most [`MAX_LEN`] bits long; the tables' tests check
    /// every table built from Annex B decodes each of its codes back.
    pub(crate) fn new(codes: &[(&str, T)]) -> Self {
        let mut groups = [Group::default(); MAX_LEN as usize];
        let mut zeros = None;
        let parsed: Vec<(u32, u32, T)> = codes
            .iter()
            .map(|&(code, value)| {
                let (bits, len) = parse(code);
                (bits, len, value)
            })
            .collect();
        for &(bits, len, value) in &parsed {
            if bits == 0 {
                zeros = Some(Entry {
                    value,
                    len: len as u8,
                });
                continue;
            }
            let z = len - (32 - bits.leading_zeros());
            if let Some(g) = groups.get_mut(z as usize) {
                g.bits = g.bits.max((len - z - 1) as u8);
            }
        }
        let mut start = 0u16;
        for g in &mut groups {
            g.start = start;
            start = start.saturating_add(1 << g.bits);
        }
        let mut entries = vec![Entry::default(); usize::from(start)];
        for &(bits, len, value) in parsed.iter().filter(|c| c.0 != 0) {
            let z = len - (32 - bits.leading_zeros());
            let suffix_len = len - z - 1;
            let suffix = bits & ((1 << suffix_len) - 1);
            let Some(g) = groups.get(z as usize) else {
                continue;
            };
            let spare = u32::from(g.bits) - suffix_len;
            let first = usize::from(g.start) + ((suffix << spare) as usize);
            let count = 1usize << spare;
            for e in entries.iter_mut().skip(first).take(count) {
                *e = Entry {
                    value,
                    len: len as u8,
                };
            }
        }
        let mut vlc = Self {
            groups,
            entries,
            zeros,
            short: Vec::new(),
        };
        vlc.short = (0..1 << SHORT)
            .map(|prefix: u32| {
                let (low, high) = (
                    prefix << (32 - SHORT),
                    (prefix << (32 - SHORT)) | (u32::MAX >> SHORT),
                );
                match (vlc.long(low), vlc.long(high)) {
                    (Some(a), Some(b)) if a.1 == b.1 && a.1 <= SHORT => Entry {
                        value: a.0,
                        len: a.1 as u8,
                    },
                    _ => Entry::default(),
                }
            })
            .collect();
        vlc
    }

    /// The value of the code at `bits`'s position and its length, without moving past it;
    /// `None` if no code of the table starts there.
    #[inline]
    pub(crate) fn peek(&self, bits: &Bits<'_>) -> Option<(T, u32)> {
        self.lookup(bits.peek(32))
    }

    /// The value and length of the code at the top of `window`, the next 32 bits.
    #[inline]
    pub(crate) fn lookup(&self, window: u32) -> Option<(T, u32)> {
        if let Some(e) = self.short.get((window >> (32 - SHORT)) as usize)
            && e.len > 0
        {
            return Some((e.value, u32::from(e.len)));
        }
        self.long(window)
    }

    /// [`Vlc::lookup`] through the groups of codes.
    #[inline]
    fn long(&self, window: u32) -> Option<(T, u32)> {
        let window = window >> (32 - MAX_LEN);
        let z = window.leading_zeros() - (32 - MAX_LEN);
        if let Some(e) = self.zeros
            && z >= u32::from(e.len)
        {
            return Some((e.value, u32::from(e.len)));
        }
        let g = self.groups.get(z as usize)?;
        let after = MAX_LEN - z - 1;
        let suffix = (window & ((1 << after) - 1)) >> (after - u32::from(g.bits));
        let e = self.entries.get(usize::from(g.start) + suffix as usize)?;
        (e.len > 0).then_some((e.value, u32::from(e.len)))
    }

    /// Reads a code and gives its value, or `None` if no code of the table starts here.
    #[inline]
    pub(crate) fn read(&self, bits: &mut Bits<'_>) -> Option<T> {
        let (value, len) = self.peek(bits)?;
        bits.skip(len);
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_each_code_and_refuses_gaps() {
        let vlc = Vlc::new(&[("1", 1u8), ("01", 2), ("00", 9)]);
        assert!(
            vlc.peek(&Bits::new(&[0b1000_0000]))
                .is_some_and(|v| v == (1, 1))
        );
        assert!(
            vlc.peek(&Bits::new(&[0b0100_0000]))
                .is_some_and(|v| v == (2, 2))
        );
        // "00" takes whatever starts with two zeros, as no other code does.
        assert!(
            vlc.peek(&Bits::new(&[0b0011_0000]))
                .is_some_and(|v| v == (9, 2))
        );
        let gaps = Vlc::new(&[("1", 1u8), ("011", 2)]);
        assert!(gaps.peek(&Bits::new(&[0b0100_0000])).is_none());
        assert!(gaps.peek(&Bits::new(&[0, 0, 0])).is_none());
    }
}
