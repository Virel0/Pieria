//! Huffman codes from their lengths (RFC 1951, section 3.2.2), decoded by table lookup.
//!
//! A table answers for the next `root` bits at once: each of its first 2^root entries holds what
//! the code those bits start with means and the code's length, or, for codes longer than
//! `root` bits, where a second table for the bits after them starts. Codes are packed most
//! significant bit first while the stream is read least significant first, so entries are
//! indexed by each code's bits reversed.

use pieria_core::Error;

use crate::bits::Bits;
use crate::invalid;

/// The longest code deflate allows.
pub(crate) const MAX_BITS: usize = 15;

/// An entry that points at a second table: its start in the high 16 bits, its index width in
/// bits 8 to 11.
const LINK: u32 = 1 << 15;

/// What an entry's code is, in bits 8 and 9: a literal (or code length) whose value is the
/// symbol, the start of a match whose value is a base to add extra bits to, the end of a block,
/// or a symbol deflate doesn't define.
pub(crate) const KIND: u32 = 3 << 8;
/// See [`KIND`].
pub(crate) const LITERAL: u32 = 0;
/// See [`KIND`].
pub(crate) const MATCH: u32 = 1 << 8;
/// See [`KIND`].
pub(crate) const END: u32 = 2 << 8;
/// See [`KIND`].
pub(crate) const UNDEFINED: u32 = 3 << 8;

/// An entry's value: a symbol, or a base for a match's length or distance.
#[inline]
pub(crate) fn value(entry: u32) -> u32 {
    entry >> 16
}

/// How many extra bits follow an entry's code.
#[inline]
pub(crate) fn extra(entry: u32) -> u32 {
    (entry >> 4) & 0x0F
}

/// A decoding table: entries of `value << 16 | kind | extra << 4 | length`, a length of 0
/// marking bits no code starts with.
#[derive(Debug)]
pub(crate) struct Table {
    entries: Vec<u32>,
    root: u32,
}

impl Table {
    /// The table for a code whose symbol `n` is `lengths[n]` bits long (0 for unused), looking
    /// `root` bits (at most 10) up at once. Refuses lengths that give more codes than there are
    /// bit patterns for (oversubscribed), or leave patterns unused (incomplete), except for one
    /// code of one bit, which RFC 1951 allows for a lone distance and whose unused pattern is
    /// refused only if it's read; and except no codes at all, a block without distances.
    pub(crate) fn new(lengths: &[u8], root: u32, at: u64) -> Result<Self, Error> {
        Self::with(lengths, root, at, |symbol| (symbol as u32) << 16)
    }

    /// As [`new`](Self::new), with `meaning` giving each symbol's entry bits other than its
    /// length: value, kind and extra bits.
    pub(crate) fn with(
        lengths: &[u8],
        root: u32,
        at: u64,
        meaning: impl Fn(usize) -> u32,
    ) -> Result<Self, Error> {
        let mut count = [0u32; MAX_BITS + 1];
        for &len in lengths {
            let slot = count
                .get_mut(usize::from(len))
                .ok_or(invalid(at, "a Huffman code longer than 15 bits"))?;
            *slot += 1;
        }
        count[0] = 0;
        let used: u32 = count.iter().sum();
        // Patterns left after each length takes its codes: below zero is oversubscribed.
        let mut left: i64 = 1;
        for &c in count.iter().skip(1) {
            left = (left << 1) - i64::from(c);
            if left < 0 {
                return Err(invalid(at, "an oversubscribed Huffman code"));
            }
        }
        if left > 0 && used > 0 && !(used == 1 && count[1] == 1) {
            return Err(invalid(at, "an incomplete Huffman code"));
        }
        let mut next = [0u32; MAX_BITS + 1];
        let mut code = 0u32;
        for bits in 1..=MAX_BITS {
            code = (code + count.get(bits - 1).copied().unwrap_or(0)) << 1;
            if let Some(slot) = next.get_mut(bits) {
                *slot = code;
            }
        }
        // Each used symbol's entry, its code's length, and the code reversed so its first bit
        // is lowest.
        let mut codes = Vec::with_capacity(lengths.len());
        for (symbol, &len) in lengths.iter().enumerate() {
            if len == 0 {
                continue;
            }
            let slot = next
                .get_mut(usize::from(len))
                .ok_or(invalid(at, "a Huffman code longer than 15 bits"))?;
            let len = u32::from(len);
            codes.push((meaning(symbol) | len, len, reverse(*slot, len)));
            *slot += 1;
        }
        Ok(Self {
            entries: fill(&codes, root),
            root,
        })
    }

    /// The entry for the next code in `bits`.
    #[inline]
    pub(crate) fn decode(&self, bits: &mut Bits<'_>) -> Result<u32, Error> {
        if bits.held() < MAX_BITS as u32 {
            bits.refill();
        }
        let peek = bits.peek();
        let mut entry = self.entry(peek & ((1 << self.root) - 1));
        if entry & LINK != 0 {
            let width = (entry >> 8) & 0x0F;
            let index = (entry >> 16) + ((peek >> self.root) & ((1 << width) - 1));
            entry = self.entry(index);
        }
        let len = entry & 0x0F;
        if len == 0 {
            // Fewer bits than the longest code after a refill means the data ran out first.
            return Err(if bits.held() < MAX_BITS as u32 {
                bits.ended()
            } else {
                invalid(bits.at(), "a Huffman code its table doesn't have")
            });
        }
        bits.consume(len)?;
        Ok(entry)
    }

    fn entry(&self, index: u32) -> u32 {
        self.entries.get(index as usize).copied().unwrap_or(0)
    }
}

/// The entries for `codes` (entry, length, reversed code): the root table, then a second table
/// for each root pattern that longer codes start with, as wide as the longest of them needs.
fn fill(codes: &[(u32, u32, u32)], root: u32) -> Vec<u32> {
    let mask = (1u32 << root) - 1;
    let mut entries = links(codes, root);
    for &(entry, len, rev) in codes {
        let (start, width, low, step_bits) = if len <= root {
            (0, root, rev, len)
        } else {
            let link = entries.get((rev & mask) as usize).copied().unwrap_or(0);
            (link >> 16, (link >> 8) & 0x0F, rev >> root, len - root)
        };
        // Every index whose low `step_bits` bits are this code.
        let mut index = low;
        while index < 1 << width {
            if let Some(e) = entries.get_mut((start + index) as usize) {
                *e = entry;
            }
            index += 1 << step_bits;
        }
    }
    entries
}

/// The root table with the links to second tables in place, and room for those tables.
fn links(codes: &[(u32, u32, u32)], root: u32) -> Vec<u32> {
    let mask = (1u32 << root) - 1;
    let mut longest = vec![0u32; 1 << root];
    for &(_, len, rev) in codes.iter().filter(|c| c.1 > root) {
        if let Some(l) = longest.get_mut((rev & mask) as usize) {
            *l = (*l).max(len - root);
        }
    }
    let mut entries = vec![0u32; 1 << root];
    for (prefix, &width) in longest.iter().enumerate().filter(|(_, w)| **w > 0) {
        let start = entries.len() as u32;
        entries.resize(entries.len() + (1usize << width), 0);
        if let Some(e) = entries.get_mut(prefix) {
            *e = start << 16 | LINK | width << 8;
        }
    }
    entries
}

/// The low `len` bits of `code`, in reverse order.
fn reverse(code: u32, len: u32) -> u32 {
    code.reverse_bits() >> (32 - len)
}

#[cfg(test)]
mod tests;
