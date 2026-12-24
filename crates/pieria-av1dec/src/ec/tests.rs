use super::*;
use crate::craft::Rng;

/// The symbol decoder as the specification writes it (8.2), a bit at a time.
struct Plain<'a> {
    data: &'a [u8],
    position: usize,
    value: u32,
    range: u32,
    max_bits: i64,
}

impl<'a> Plain<'a> {
    fn new(data: &'a [u8]) -> Self {
        let mut plain = Self {
            data,
            position: 0,
            value: 0,
            range: 1 << 15,
            max_bits: 8 * data.len() as i64 - 15,
        };
        let bits = (data.len() * 8).min(15) as u32;
        let buf = plain.bits(bits);
        plain.value = ((1 << 15) - 1) ^ (buf << (15 - bits));
        plain
    }

    fn bits(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |x, _| {
            let bit = (self.data[self.position >> 3] >> (7 - (self.position & 7))) & 1;
            self.position += 1;
            (x << 1) | u32::from(bit)
        })
    }

    fn symbol(&mut self, cdf: &[u16]) -> usize {
        let n = cdf.len() - 1;
        let mut cur = self.range;
        let mut symbol = 0;
        let prev = loop {
            let prev = cur;
            let f = 32768 - u32::from(cdf[symbol]);
            cur = ((self.range >> 8) * (f >> EC_PROB_SHIFT)) >> (7 - EC_PROB_SHIFT);
            cur += EC_MIN_PROB * (n - symbol - 1) as u32;
            if self.value >= cur {
                break prev;
            }
            symbol += 1;
        };
        self.range = prev - cur;
        self.value -= cur;
        let bits = 15 - floor_log2(self.range);
        self.range <<= bits;
        let num = i64::from(bits).min(self.max_bits.max(0)) as u32;
        let padded = self.bits(num) << (bits - num);
        self.value = padded ^ (((self.value + 1) << bits) - 1);
        self.max_bits -= i64::from(bits);
        symbol
    }

    fn ended_well(&self) -> bool {
        let trailing = self.position as i64 - (self.max_bits + 15).min(15);
        if self.max_bits < -14 || trailing < 0 {
            return false;
        }
        let bit = |i: usize| {
            self.data
                .get(i >> 3)
                .map_or(0, |b| (b >> (7 - (i & 7))) & 1)
        };
        let after = trailing as usize + 1..self.data.len() * 8;
        bit(trailing as usize) == 1 && after.into_iter().all(|i| bit(i) == 0)
    }
}

/// A CDF of `n` symbols with no symbol impossible.
fn any_cdf(rng: &mut Rng, n: usize) -> Vec<u16> {
    let mut cdf: Vec<u16> = (0..n - 1).map(|_| 1 + rng.below(32766) as u16).collect();
    cdf.sort_unstable();
    cdf.push(32768);
    cdf.push(rng.below(33) as u16);
    cdf
}

#[test]
fn the_window_gives_the_symbols_of_a_bit_at_a_time() {
    let mut rng = Rng::new(3);
    let mut ended = [0; 2];
    for round in 0..600 {
        // Of the short ones most symbols are read from the padding.
        let len = rng.below(if round % 2 == 0 { 40 } else { 400 }) as usize;
        let mut data: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        for byte in data.iter_mut().rev().take(rng.below(6) as usize) {
            *byte = [0, 0x80, 0xFF][rng.below(3) as usize];
        }
        let mut cdfs: Vec<Vec<u16>> = [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16]
            .map(|n| any_cdf(&mut rng, n))
            .to_vec();
        let adapting = rng.one_in(2);
        let (mut reader, mut plain) = (Reader::new(&data, adapting), Plain::new(&data));
        for _ in 0..rng.below(8 * len as u64 / 2 + 40) {
            let i = rng.below(cdfs.len() as u64 + 1) as usize;
            if let Some(cdf) = cdfs.get_mut(i) {
                let mut other = cdf.clone();
                let symbol = plain.symbol(cdf);
                if adapting {
                    adapt(cdf, symbol);
                }
                assert_eq!(reader.symbol(&mut other), symbol);
                assert_eq!(&other, cdf);
            } else {
                assert_eq!(
                    usize::from(reader.bool()),
                    plain.symbol(&[1 << 14, 1 << 15, 0])
                );
            }
            assert_eq!(reader.max_bits(), plain.max_bits);
            assert_eq!(reader.range, plain.range);
            assert_eq!((reader.window >> VALUE_AT) as u32, plain.value);
        }
        assert_eq!(reader.ended_inside(), plain.max_bits >= -14);
        assert_eq!(reader.ended_well(), plain.ended_well(), "{data:?}");
        // The same place in the data, closed there as a tile is, and one bit further on.
        let trailing = plain.position as i64 - (plain.max_bits + 15).min(15);
        for (at, ends) in [(trailing, plain.max_bits >= -14), (trailing + 1, false)] {
            let mut closed = data.clone();
            for bit in trailing.max(0) as usize..8 * len {
                let value = u8::from(bit as i64 == at) << (7 - (bit & 7));
                closed[bit >> 3] = closed[bit >> 3] & !(0x80 >> (bit & 7)) | value;
            }
            let mut reader = reader.clone();
            reader.data = &closed;
            let ends = ends && trailing < 8 * len as i64;
            assert_eq!(reader.ended_well(), ends, "{closed:?}");
            ended[usize::from(ends)] += 1;
        }
    }
    assert!(ended.iter().all(|&n| n > 100), "{ended:?}");
}

#[test]
fn a_bool_leaves_the_range_its_length_would() {
    // Of every range, both parts, as `RenormalizeSymbolDecoder` shifts them.
    for range in 1 << 15..1 << 16 {
        let cur = ((range >> 8) << 7) + 4;
        for (value, left) in [(cur - 1, cur), (cur, range - cur)] {
            let mut reader = Reader::new(&[0; 16], false);
            (reader.range, reader.window) = (range, u64::from(value) << VALUE_AT);
            let ahead = reader.ahead;
            assert_eq!(reader.bool(), value < cur, "{range}");
            let bits = 15 - left.ilog2();
            assert_eq!(reader.range, left << bits, "{range} {value}");
            assert_eq!((reader.ahead - (ahead - bits as i32)) & 7, 0);
        }
    }
}
