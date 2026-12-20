//! The symbol decoder of section 8.2, written out step by step from the specification's text,
//! and the encoder checked against it.

use super::SymbolWriter;

/// The decoder of 8.2, as the specification words it.
pub(crate) struct SymbolReader<'a> {
    data: &'a [u8],
    /// Bits read so far: `get_position()`.
    position: usize,
    value: u32,
    range: u32,
    max_bits: i64,
    adapt: bool,
}

impl<'a> SymbolReader<'a> {
    /// `init_symbol( sz )` over all of `data` (8.2.2).
    pub(crate) fn new(data: &'a [u8], adapt: bool) -> Self {
        let mut reader = Self {
            data,
            position: 0,
            value: 0,
            range: 1 << 15,
            max_bits: 8 * data.len() as i64 - 15,
            adapt,
        };
        let num_bits = (data.len() * 8).min(15) as u32;
        let buf = reader.f(num_bits);
        let padded = buf << (15 - num_bits);
        reader.value = ((1 << 15) - 1) ^ padded;
        reader
    }

    fn f(&mut self, n: u32) -> u32 {
        let mut x = 0;
        for _ in 0..n {
            let bit = (self.data[self.position / 8] >> (7 - self.position % 8)) & 1;
            x = 2 * x + u32::from(bit);
            self.position += 1;
        }
        x
    }

    /// `read_symbol( cdf )` (8.2.6).
    pub(crate) fn symbol(&mut self, cdf: &mut [u16]) -> usize {
        let n = cdf.len() - 1;
        let mut cur = self.range;
        let mut symbol: i64 = -1;
        let mut prev;
        loop {
            symbol += 1;
            prev = cur;
            let f = (1 << 15) - u32::from(cdf[symbol as usize]);
            cur = ((self.range >> 8) * (f >> 6)) >> 1;
            cur += 4 * (n as u32 - symbol as u32 - 1);
            if self.value >= cur {
                break;
            }
        }
        self.range = prev - cur;
        self.value -= cur;
        let bits = 15 - (31 - self.range.leading_zeros());
        self.range <<= bits;
        let num_bits = i64::from(bits).min(self.max_bits.max(0)) as u32;
        let new_data = self.f(num_bits);
        let padded = new_data << (bits - num_bits);
        self.value = padded ^ (((self.value + 1) << bits) - 1);
        self.max_bits -= i64::from(bits);
        let symbol = symbol as usize;
        if self.adapt {
            let rate = 3
                + u32::from(cdf[n] > 15)
                + u32::from(cdf[n] > 31)
                + (31 - (n as u32).leading_zeros()).min(2);
            let mut tmp = 0;
            for (i, p) in cdf.iter_mut().enumerate().take(n - 1) {
                if i == symbol {
                    tmp = 1 << 15;
                }
                if tmp < *p {
                    *p -= (*p - tmp) >> rate;
                } else {
                    *p += (tmp - *p) >> rate;
                }
            }
            cdf[n] += u16::from(cdf[n] < 32);
        }
        symbol
    }

    /// `read_bool()` (8.2.3).
    pub(crate) fn bool(&mut self) -> bool {
        let mut cdf = [1 << 14, 1 << 15, 0];
        let adapt = self.adapt;
        self.adapt = false;
        let bit = self.symbol(&mut cdf) == 1;
        self.adapt = adapt;
        bit
    }

    /// `exit_symbol()` (8.2.4), checking the conformance requirements on the padding.
    pub(crate) fn exit(&mut self) {
        assert!(
            self.max_bits >= -14,
            "read {} bits past the end",
            -self.max_bits
        );
        let trailing = self.position as i64 - (self.max_bits + 15).min(15);
        let end = self.position as i64 + self.max_bits.max(0);
        assert_eq!(end, 8 * self.data.len() as i64);
        let bit = |p: i64| (self.data[p as usize / 8] >> (7 - p as usize % 8)) & 1;
        assert_eq!(bit(trailing), 1, "the trailing bit");
        for p in trailing + 1..end {
            assert_eq!(bit(p), 0, "padding bit {p}");
        }
    }
}

/// A small deterministic generator, so failures repeat.
pub(crate) struct Lcg(pub(crate) u64);

impl Lcg {
    pub(crate) fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }

    pub(crate) fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

/// A random CDF of `n` symbols, each at least one in 32768.
fn random_cdf(rng: &mut Lcg, n: usize) -> Vec<u16> {
    let mut cuts: Vec<u16> = (0..n - 1).map(|_| 1 + rng.below(32766) as u16).collect();
    cuts.sort_unstable();
    for i in 1..cuts.len() {
        if cuts[i] <= cuts[i - 1] {
            cuts[i] = cuts[i - 1] + 1;
        }
    }
    cuts.retain(|&c| c < 32768);
    while cuts.len() < n - 1 {
        cuts.push(32767);
    }
    cuts.push(32768);
    cuts.push(0);
    cuts
}

#[test]
fn an_empty_tile_is_the_trailing_bit_alone() {
    let bytes = SymbolWriter::new(true, usize::MAX).finish().unwrap();
    assert_eq!(bytes, [0x80]);
    SymbolReader::new(&bytes, true).exit();
}

#[test]
fn a_zero_bool_worked_by_hand() {
    // cur(0) = ((32768 >> 8) * (16384 >> 6) >> 1) + 4 = 16388. Symbol 0 keeps the top
    // 32768 - 16388 = 16380 of the range with L = 0; two bits of renormalization leave 17 bits
    // shifted in, so the trailing one is bit 2: 0b001, padded to 0x20.
    let mut w = SymbolWriter::new(true, usize::MAX);
    w.bool(false);
    let bytes = w.finish().unwrap();
    assert_eq!(bytes, [0x20]);
    let mut r = SymbolReader::new(&bytes, true);
    assert!(!r.bool());
    r.exit();
}

#[test]
fn a_one_bool_worked_by_hand() {
    // Symbol 1 adds 32768 - 16388 = 16380 to L and keeps 16388; one bit of renormalization
    // gives L = 32760 in 16 bits. The value with bit 14 set and zeros below it at or above L is
    // 49152 = 0b11 << 14, so the bytes are 0b11 then the padding: 0xc0.
    let mut w = SymbolWriter::new(true, usize::MAX);
    w.bool(true);
    let bytes = w.finish().unwrap();
    assert_eq!(bytes, [0xc0]);
    let mut r = SymbolReader::new(&bytes, true);
    assert!(r.bool());
    r.exit();
}

#[test]
fn a_three_symbol_cdf_worked_by_hand() {
    // Default_Skip_Cdf's first context is { 31671, 32768, 0 }: a skip of 1 has odds
    // (32768 - 31671) / 32768. cur(0) = (128 * ((32768 - 31671) >> 6) >> 1) + 4 = 1092, so
    // symbol 1 keeps the bottom 1092 of the range, L = 32768 - 1092 = 31676.
    let mut cdf = [31671, 32768, 0];
    let mut w = SymbolWriter::new(true, usize::MAX);
    w.symbol(1, &mut cdf);
    // The adaptation of 8.2.6 with rate 3 + 0 + 0 + 1 = 4 moves cdf[0], below the symbol
    // coded, towards 0: 31671 - (31671 >> 4).
    assert_eq!(cdf, [31671 - (31671 >> 4), 32768, 1]);
    let bytes = w.finish().unwrap();
    let mut read = [31671, 32768, 0];
    let mut r = SymbolReader::new(&bytes, true);
    assert_eq!(r.symbol(&mut read), 1);
    assert_eq!(read, cdf);
    r.exit();
}

#[test]
fn literals_go_most_significant_first() {
    let mut w = SymbolWriter::new(false, usize::MAX);
    w.literal(5, 0b10110);
    w.literal(12, 0xabc);
    let bytes = w.finish().unwrap();
    let mut r = SymbolReader::new(&bytes, false);
    let mut read = |n: u32| (0..n).fold(0, |x, _| 2 * x + u32::from(r.bool()));
    assert_eq!(read(5), 0b10110);
    assert_eq!(read(12), 0xabc);
    r.exit();
}

/// Codes random symbols with random CDFs and reads them back with the specification's decoder,
/// with the same adaptation on both sides.
fn round_trip(seed: u64, count: usize, adapt: bool) {
    let mut rng = Lcg(seed);
    let mut tables: Vec<Vec<u16>> = (0..8)
        .map(|_| {
            let n = 2 + rng.below(15) as usize;
            random_cdf(&mut rng, n)
        })
        .collect();
    let start = tables.clone();
    let mut coded = Vec::new();
    let mut w = SymbolWriter::new(adapt, usize::MAX);
    for _ in 0..count {
        let t = rng.below(tables.len() as u32) as usize;
        let n = tables[t].len() - 1;
        // Mostly the likeliest symbols, sometimes any, and some raw bits.
        let kind = rng.below(10);
        if kind == 0 {
            let bit = rng.below(2) == 1;
            w.bool(bit);
            coded.push((usize::MAX, usize::from(bit)));
        } else {
            let s = if kind < 6 {
                rng.below(2.min(n as u32))
            } else {
                rng.below(n as u32)
            } as usize;
            w.symbol(s, &mut tables[t]);
            coded.push((t, s));
        }
    }
    let bytes = w.finish().unwrap();
    let mut tables = start;
    let mut r = SymbolReader::new(&bytes, adapt);
    for (i, &(t, s)) in coded.iter().enumerate() {
        if t == usize::MAX {
            assert_eq!(usize::from(r.bool()), s, "bool {i}, seed {seed}");
        } else {
            assert_eq!(r.symbol(&mut tables[t]), s, "symbol {i}, seed {seed}");
        }
    }
    r.exit();
}

#[test]
fn random_symbols_round_trip_through_the_specification_decoder() {
    for seed in 0..300 {
        round_trip(seed, 1 + seed as usize * 7, seed % 3 != 0);
    }
}

#[test]
fn long_runs_carry_through_many_bytes() {
    // Long runs of the likeliest symbol of a skewed CDF make runs of 0xff bytes that a later
    // carry has to cross.
    for seed in 0..20 {
        let mut rng = Lcg(seed);
        let mut w = SymbolWriter::new(false, usize::MAX);
        let cdf = [32700u16, 32768, 0];
        let mut coded = Vec::new();
        for _ in 0..20_000 {
            let s = usize::from(rng.below(400) == 0);
            w.symbol(s, &mut cdf.clone());
            coded.push(s);
        }
        let bytes = w.finish().unwrap();
        let mut r = SymbolReader::new(&bytes, false);
        for &s in &coded {
            assert_eq!(r.symbol(&mut cdf.clone()), s);
        }
        r.exit();
    }
}

#[test]
fn the_buffer_never_grows_past_the_budget() {
    // Even odds: each bool takes a bit. 20,000 of them need 2,500 bytes; a budget of 1,000
    // stops the buffer there and refuses the tile, and one of 3,000 holds it.
    let mut rng = Lcg(9);
    let bits: Vec<bool> = (0..20_000).map(|_| rng.below(2) == 1).collect();
    let mut w = SymbolWriter::new(false, 1000);
    for &b in &bits {
        w.bool(b);
        assert!(w.capacity() <= 1000);
    }
    assert!(w.finish().is_none());
    let mut w = SymbolWriter::new(false, 3000);
    for &b in &bits {
        w.bool(b);
        assert!(w.capacity() <= 3000);
    }
    let bytes = w.finish().unwrap();
    assert!(bytes.len() >= 2500);
    let mut r = SymbolReader::new(&bytes, false);
    for &b in &bits {
        assert_eq!(r.bool(), b);
    }
    r.exit();
}

#[test]
fn a_bool_is_a_symbol_of_two_as_likely_as_each_other() {
    // `bool` has a short way of its own; it must be the CDF of 8.2.3 coded as any other.
    let mut rng = Lcg(11);
    for count in [1, 7, 8, 31, 32, 33, 500, 4000] {
        let (mut bools, mut symbols) = (
            SymbolWriter::new(false, usize::MAX),
            SymbolWriter::new(false, usize::MAX),
        );
        let mut cdf = random_cdf(&mut rng, 5);
        for i in 0..count {
            let bit = rng.below(2) == 1;
            bools.bool(bit);
            symbols.symbol(usize::from(bit), &mut [1 << 14, 1 << 15, 0]);
            // Other symbols between them, so the range isn't a power of two.
            if i % 3 == 0 {
                let s = rng.below(4) as usize;
                bools.symbol(s, &mut cdf);
                symbols.symbol(s, &mut cdf);
            }
        }
        assert_eq!(bools.finish(), symbols.finish(), "{count} bits");
    }
}

#[test]
fn bytes_given_out_four_at_a_time_end_at_any_length() {
    // Every number of bits pending at the end, with and without a group of four given out:
    // the specification's decoder reads each symbol back and exits cleanly.
    let mut lengths = std::collections::BTreeSet::new();
    for count in 0..200 {
        let mut rng = Lcg(count);
        let mut w = SymbolWriter::new(false, usize::MAX);
        let bits: Vec<bool> = (0..count).map(|_| rng.below(2) == 1).collect();
        for &bit in &bits {
            w.bool(bit);
        }
        let bytes = w.finish().unwrap();
        lengths.insert(bytes.len());
        let mut r = SymbolReader::new(&bytes, false);
        for (i, &bit) in bits.iter().enumerate() {
            assert_eq!(r.bool(), bit, "bit {i} of {count}");
        }
        r.exit();
    }
    // A bit takes a bit: up to 199 of them end in every length up to 25 bytes.
    assert!(lengths.iter().copied().eq(1..=25), "{lengths:?}");
}
