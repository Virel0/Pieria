use super::*;

/// The arithmetic decoder, bit by bit as 9.3.1.2 and 9.3.3.2 give it.
struct Model<'a> {
    data: &'a [u8],
    at: usize,
    range: u32,
    offset: u32,
    ctx: [u8; CONTEXTS],
}

impl<'a> Model<'a> {
    fn new(data: &'a [u8], ctx: [u8; CONTEXTS]) -> Self {
        let mut m = Self {
            data,
            at: 0,
            range: 510,
            offset: 0,
            ctx,
        };
        m.start();
        m
    }

    fn start(&mut self) {
        (self.range, self.offset) = (510, 0);
        for _ in 0..9 {
            self.offset = self.offset << 1 | self.bit();
        }
    }

    fn bit(&mut self) -> u32 {
        let byte = self.data.get(self.at / 8).copied().unwrap_or(0);
        self.at += 1;
        u32::from(byte >> (7 - (self.at - 1) % 8) & 1)
    }

    fn renorm(&mut self) {
        while self.range < 256 {
            self.range <<= 1;
            self.offset = self.offset << 1 | self.bit();
        }
    }

    fn decision(&mut self, ctx: usize) -> bool {
        let s = self.ctx[ctx];
        let (state, mut mps) = (usize::from(s >> 1), s & 1);
        let lps = u32::from(RANGE_LPS[state][(self.range >> 6 & 3) as usize]);
        self.range -= lps;
        let bin;
        let next;
        if self.offset >= self.range {
            bin = mps ^ 1;
            self.offset -= self.range;
            self.range = lps;
            if state == 0 {
                mps ^= 1;
            }
            next = TRANS_LPS[state];
        } else {
            bin = mps;
            next = (state as u8 + 1).min(62);
        }
        self.ctx[ctx] = next << 1 | mps;
        self.renorm();
        bin == 1
    }

    fn bypass(&mut self) -> bool {
        self.offset = self.offset << 1 | self.bit();
        let one = self.offset >= self.range;
        if one {
            self.offset -= self.range;
        }
        one
    }

    fn terminate(&mut self) -> bool {
        self.range -= 2;
        if self.offset >= self.range {
            return true;
        }
        self.renorm();
        false
    }
}

fn next(s: &mut u32) -> u32 {
    *s ^= *s << 13;
    *s ^= *s >> 17;
    *s ^= *s << 5;
    *s
}

#[test]
fn bins_come_back_from_the_specifications_decoder() {
    // Runs of bins skewed every way, so that contexts go to both ends and long runs of ones
    // carry; bypassed runs; and samples in the middle.
    for seed in 1..200u32 {
        let mut s = seed.wrapping_mul(2_654_435_761) | 1;
        let mut c = Cabac::new(vec![0xAB], seed % 2 == 0, (seed % 52) as u8);
        let ctx = c.ctx;
        let skew = seed % 7;
        let mut coded = Vec::new();
        for i in 0..3000 {
            let r = next(&mut s) >> 4;
            if i == 1500 && seed % 3 == 0 {
                c.terminate(true);
                c.raw((0..5).map(|v| v * 50));
                coded.push((2, 0, true));
                continue;
            }
            match r % 5 {
                0 => {
                    let bin = r >> 8 & 1 == 1 || skew == 6;
                    c.bypass(1, u32::from(bin));
                    coded.push((1, 0, bin));
                }
                1 if r % 64 == 1 => {
                    c.terminate(false);
                    coded.push((2, 0, false));
                }
                _ => {
                    let ctx = (r >> 5) as usize % if skew < 3 { 3 } else { CONTEXTS };
                    let bin = (r >> 16) % 8 < skew;
                    c.decision(ctx, bin);
                    coded.push((0, ctx, bin));
                }
            }
        }
        c.terminate(true);
        let bits = c.bits();
        let (data, bins) = c.finish();
        assert_eq!(bins, coded.len() as u64 + 1);
        assert_eq!(data[0], 0xAB);
        assert!(bits.abs_diff(8 * data.len()) < 16);
        let mut m = Model::new(&data[1..], ctx);
        for (i, &(kind, ctx, bin)) in coded.iter().enumerate() {
            let got = match kind {
                0 => m.decision(ctx),
                1 => m.bypass(),
                _ => m.terminate(),
            };
            assert_eq!(got, bin, "seed {seed}, bin {i}");
            if kind == 2 && bin {
                // The last bit read is the one a slice would stop with (9.3.1.2).
                assert_eq!(data[1 + (m.at - 1) / 8] >> (7 - (m.at - 1) % 8) & 1, 1);
                m.at = m.at.next_multiple_of(8);
                for v in 0..5 {
                    assert_eq!(data[1 + m.at / 8], v * 50);
                    m.at += 8;
                }
                m.start();
            }
        }
        assert!(m.terminate());
        // The last bit read is the stop bit, and only zeros follow it in its byte.
        let last = m.at - 1;
        assert_eq!(last / 8 + 2, data.len());
        assert_eq!(data[data.len() - 1] << (last % 8), 0x80);
    }
}

#[test]
fn bins_of_levels_are_counted_as_they_are_coded() {
    use super::residual::Category;
    use crate::blocks::level_bits_and_bins;
    let check = |size: usize, blocks: &[Vec<i16>], name: &str| {
        let mut cabac = Cabac::new(Vec::new(), true, 26);
        for block in blocks {
            if size == 16 {
                cabac.coded_block_flag(Category::Luma4x4, 0, true);
                cabac.residual_block(Category::Luma4x4, block);
            } else {
                cabac.residual_block(Category::Luma8x8, block);
            }
        }
        let (_, bins) = cabac.finish();
        let (_, empty) = Cabac::new(Vec::new(), true, 26).finish();
        let levels = blocks.concat();
        let long = if size == 64 { levels.len() } else { 0 };
        let (_, counted) = level_bits_and_bins(&levels, long);
        assert_eq!(u64::from(counted), bins - empty, "{size}: {name}");
    };
    let mut s = 5;
    for size in [16, 64] {
        // One level in every place.
        for place in 0..size {
            for level in [1, -1, 2, 8, 14, -15, 16, 17, 300, -2_063] {
                let mut block = vec![0; size];
                block[place] = level;
                check(size, &[block], &format!("{level} at {place}"));
            }
        }
        for few in [1, 2, 6, 40] {
            for most in [1, 3, 14, 40, 2_000] {
                // Blocks that have a level in one of `few` places, and one somewhere.
                let blocks: Vec<_> = (0..200)
                    .map(|_| {
                        let sure = next(&mut s) as usize % size;
                        let level = |place| {
                            let some = next(&mut s).is_multiple_of(few) || place == sure;
                            i16::from(some) * (1 + (next(&mut s) % most) as i16)
                        };
                        (0..size).map(level).collect()
                    })
                    .collect();
                check(size, &blocks, &format!("one in {few} up to {most}"));
            }
        }
    }
}
