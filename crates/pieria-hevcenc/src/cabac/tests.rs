use super::*;
use crate::params::Kind;
use crate::tables::contexts::initial;

/// The encoder as the specification's flowcharts have it, a bit at a time.
struct Plain {
    low: u32,
    range: u32,
    first: bool,
    outstanding: u32,
    contexts: Contexts,
    bits: Vec<bool>,
}

impl Plain {
    fn new(contexts: Contexts) -> Self {
        Self {
            low: 0,
            range: 510,
            first: true,
            outstanding: 0,
            contexts,
            bits: Vec::new(),
        }
    }

    fn put_bit(&mut self, bit: bool) {
        if self.first {
            self.first = false;
        } else {
            self.bits.push(bit);
        }
        while self.outstanding > 0 {
            self.bits.push(!bit);
            self.outstanding -= 1;
        }
    }

    fn renormalize(&mut self) {
        while self.range < 256 {
            if self.low < 256 {
                self.put_bit(false);
            } else if self.low >= 512 {
                self.low -= 512;
                self.put_bit(true);
            } else {
                self.low -= 256;
                self.outstanding += 1;
            }
            self.range <<= 1;
            self.low <<= 1;
        }
    }

    fn decision(&mut self, at: usize, bin: bool) {
        let state = self.contexts[at];
        let (s, mps) = (usize::from(state >> 1), state & 1);
        let lps = u32::from(RANGE_LPS[s][(self.range >> 6 & 3) as usize]);
        self.range -= lps;
        self.contexts[at] = if u8::from(bin) != mps {
            self.low += self.range;
            self.range = lps;
            NEXT_LPS[s] << 1 | if s == 0 { 1 - mps } else { mps }
        } else {
            (if s < 62 { s as u8 + 1 } else { s as u8 }) << 1 | mps
        };
        self.renormalize();
    }

    fn bypass(&mut self, bin: bool) {
        self.low <<= 1;
        if bin {
            self.low += self.range;
        }
        if self.low >= 1024 {
            self.put_bit(true);
            self.low -= 1024;
        } else if self.low < 512 {
            self.put_bit(false);
        } else {
            self.low -= 512;
            self.outstanding += 1;
        }
    }

    fn terminate(&mut self, bin: bool) -> Option<Vec<u8>> {
        self.range -= 2;
        if !bin {
            self.renormalize();
            return None;
        }
        self.low += self.range;
        self.range = 2;
        self.renormalize();
        self.put_bit(self.low >> 9 & 1 != 0);
        self.bits.push(self.low >> 8 & 1 != 0);
        self.bits.push(true);
        let bytes = self.bits.chunks(8).map(|byte| {
            byte.iter()
                .enumerate()
                .fold(0u8, |b, (i, &bit)| b | u8::from(bit) << (7 - i))
        });
        let out = bytes.collect();
        *self = Self::new(self.contexts);
        Some(out)
    }
}

#[test]
fn the_coder_writes_what_the_flowcharts_do() {
    let mut seed = 12345u64;
    let mut random = move || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as u32
    };
    for run in 0..200 {
        let contexts = initial([Kind::I, Kind::P, Kind::B][run % 3], (run % 52) as i32);
        let (mut fast, mut plain) = (Coder::new(contexts), Plain::new(contexts));
        let bins = 1 + random() % 3000;
        // Runs of one value make long carries; mixed bins the rest.
        let skew = random() % 8;
        for _ in 0..bins {
            let r = random();
            let bin = if skew == 0 { true } else { r >> 8 & skew != 0 };
            match r % 7 {
                0 | 1 => {
                    fast.bypass(bin);
                    plain.bypass(bin);
                }
                2 => {
                    let n = r >> 12 & 15;
                    let value = if skew == 0 {
                        (1 << n) - 1
                    } else {
                        r >> 16 & ((1 << n) - 1)
                    };
                    fast.bypass_bits(value, n);
                    for i in (0..n).rev() {
                        plain.bypass(value >> i & 1 != 0);
                    }
                }
                3 if r >> 20 & 15 == 0 => {
                    assert_eq!(fast.terminate(true), plain.terminate(true), "run {run}");
                }
                3 => {
                    assert_eq!(fast.terminate(false), plain.terminate(false));
                }
                _ => {
                    let at = (r >> 12) as usize % CONTEXTS;
                    fast.decision(at, bin);
                    plain.decision(at, bin);
                }
            }
        }
        assert_eq!(fast.terminate(true), plain.terminate(true), "run {run}");
        assert_eq!(fast.contexts, plain.contexts);
    }
}

#[test]
fn a_counter_moves_its_contexts_as_the_coder_does() {
    let contexts = initial(Kind::P, 30);
    let (mut coder, mut counter) = (Coder::new(contexts), Counter::new(contexts));
    for i in 0..5000usize {
        let (at, bin) = (i * 7 % CONTEXTS, i * i % 5 < 2);
        coder.decision(at, bin);
        counter.decision(at, bin);
    }
    assert_eq!(coder.contexts, counter.contexts);
    // About as many bits as the coder wrote.
    let written = coder.terminate(true).unwrap().len() as u64 * 8;
    let counted = counter.bits / BIT;
    assert!(
        counted.abs_diff(written) < written / 50 + 16,
        "{counted} for {written}"
    );
}

#[test]
fn bins_kept_are_written_as_they_came() {
    let contexts = initial(Kind::B, 35);
    let (mut coder, mut kept) = (Coder::new(contexts), Kept::default());
    fn bins(b: &mut impl Bins, block: u32) {
        for i in 0..900 {
            let v = (i * i + block).wrapping_mul(40_503) >> 3 & 0xFFFF;
            match i % 3 {
                0 => b.decision(v as usize % 154, v & 256 != 0),
                1 => b.bypass(v & 1 != 0),
                _ => b.bypass_bits(v >> (16 - i % 17), i % 17),
            }
        }
    }
    for block in 0..3 {
        bins(&mut coder, block);
        bins(&mut kept, block);
        kept.end();
    }
    let mut again = Coder::new(contexts);
    (0..3).for_each(|block| kept.give(block, &mut again));
    assert_eq!(again.contexts, coder.contexts);
    assert_eq!(again.terminate(true), coder.terminate(true));
}

#[test]
fn a_counted_bin_costs_and_moves_on_as_the_tables_say() {
    for state in 0..128u8 {
        let (_, most, least) = step(state, 0);
        for bin in [false, true] {
            let mut counter = Counter::new(initial(Kind::I, 26).map(|_| state));
            counter.decision(0, bin);
            let other = usize::from(bin != (state & 1 == 1));
            let cost = COST[usize::from(state >> 1)][other];
            assert_eq!(counter.bits, u64::from(cost), "{state}");
            assert_eq!(counter.contexts[0], [most, least][other], "{state}");
        }
    }
}
