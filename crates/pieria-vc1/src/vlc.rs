//! Decoding the standard's variable length codes with lookup tables built from the codewords
//! and lengths clause 11 prints. A table is indexed by the next [`STEP`] bits; a code longer
//! than that leads to a further table indexed by the bits after them.

use crate::bits::Bits;

/// How many bits index each table level.
const STEP: u32 = 9;

/// Marks an entry that leads to a further table.
const NODE: u32 = 1 << 31;

/// A code table: the symbols of a set of prefix-free codes.
#[derive(Debug, Clone)]
pub(crate) struct Vlc {
    /// Leaf: the symbol in the low 16 bits, the code's bits within this level in bits 16 to
    /// 23. Node: the further table's start in the low 24 bits. Zero: no code.
    entries: Vec<u32>,
}

impl Vlc {
    /// A table of the codes `codes` with lengths `lens`, the symbol being each code's place.
    pub(crate) fn new<C: Copy + Into<u32>>(codes: &[C], lens: &[u8]) -> Self {
        let all: Vec<(u32, u32, u32)> = codes
            .iter()
            .zip(lens)
            .enumerate()
            .map(|(symbol, (&code, &len))| (code.into(), u32::from(len), symbol as u32))
            .collect();
        let mut vlc = Self {
            entries: Vec::new(),
        };
        vlc.level(&all, 0);
        vlc
    }

    /// Builds the table of the codes in `codes` (code, length, symbol), all sharing their
    /// first `used` bits, and returns where it starts.
    fn level(&mut self, codes: &[(u32, u32, u32)], used: u32) -> usize {
        let start = self.entries.len();
        self.entries.resize(start + (1 << STEP), 0);
        for index in 0..1u32 << STEP {
            // The codes that go on past this level with these bits.
            let longer: Vec<(u32, u32, u32)> = codes
                .iter()
                .copied()
                .filter(|&(code, len, _)| {
                    len > used + STEP && (code >> (len - used - STEP)) & ((1 << STEP) - 1) == index
                })
                .collect();
            let short = codes.iter().find(|&&(code, len, _)| {
                len > used && len <= used + STEP && {
                    let own = len - used;
                    code & ((1 << own) - 1) == index >> (STEP - own)
                }
            });
            let entry = if let Some(&(_, len, symbol)) = short {
                (symbol & 0xFFFF) | ((len - used) << 16)
            } else if longer.is_empty() {
                0
            } else {
                NODE | (self.level(&longer, used + STEP) as u32 & 0x00FF_FFFF)
            };
            if let Some(e) = self.entries.get_mut(start + index as usize) {
                *e = entry;
            }
        }
        start
    }

    /// Reads one code and gives its symbol, or None where the bits are no code of the table.
    #[inline(always)]
    pub(crate) fn read(&self, bits: &mut Bits<'_>) -> Option<u32> {
        let mut window = bits.peek32();
        let mut base = 0usize;
        loop {
            let entry = *self.entries.get(base + (window >> (32 - STEP)) as usize)?;
            if entry & NODE == 0 {
                if entry == 0 {
                    return None;
                }
                bits.skip(entry >> 16);
                return Some(entry & 0xFFFF);
            }
            bits.skip(STEP);
            window <<= STEP;
            base = (entry & 0x00FF_FFFF) as usize;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_short_and_long_codes() {
        // 1, 01, 001, then two codes of 21 bits.
        let codes: [u32; 5] = [1, 1, 1, 0, 1];
        let lens = [1u8, 2, 3, 21, 21];
        let v = Vlc::new(&codes, &lens);
        let data = [0b1010_0100, 0, 0, 0b0000_1000, 0, 0];
        let mut b = Bits::new(&data, 0);
        assert_eq!(v.read(&mut b), Some(0));
        assert_eq!(v.read(&mut b), Some(1));
        assert_eq!(v.read(&mut b), Some(2));
        assert_eq!(b.position(), 6);
        // 000…01 over 21 bits ends at bit 27.
        let mut b = Bits::new(&data, 8);
        assert_eq!(v.read(&mut b), Some(4));
        assert_eq!(b.position(), 29);
        // Twenty-one zeros: symbol 3. Twenty zeros then data's end reads as it too.
        let zeros = [0u8; 4];
        let mut b = Bits::new(&zeros, 0);
        assert_eq!(v.read(&mut b), Some(3));
    }

    #[test]
    fn refuses_bits_that_are_no_code() {
        let v = Vlc::new(&[0u32, 2], &[2, 2]);
        let mut b = Bits::new(&[0b0100_0000], 0);
        assert_eq!(v.read(&mut b), None);
    }
}
