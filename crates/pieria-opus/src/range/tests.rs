use super::encoder::Encoder;
use super::*;

/// A small generator, so the tests are the same every run.
fn lcg(seed: &mut u32) -> u32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *seed >> 8
}

const ICDF: [u8; 5] = [200, 120, 60, 10, 0];

#[test]
fn decodes_what_was_encoded() {
    let mut seed = 1;
    for round in 0..200 {
        let ops: Vec<(u32, u32, u32)> = (0..40)
            .map(|_| {
                let kind = lcg(&mut seed) % 5;
                let a = lcg(&mut seed);
                let b = lcg(&mut seed);
                (kind, a, b)
            })
            .collect();
        let mut enc = Encoder::new(200);
        for &(kind, a, b) in &ops {
            match kind {
                0 => enc.bit_logp(a % 2 == 1, 1 + b % 15),
                1 => enc.icdf((a % 5) as usize, &ICDF, 8),
                2 => enc.uint(a % (2 + b % 100_000), 2 + b % 100_000),
                3 => enc.bits(a & ((1 << (1 + b % 25)) - 1), 1 + b % 25),
                _ => {
                    let ft = 2 + b % 1000;
                    let s = a % ft;
                    enc.encode(s, s + 1, ft);
                }
            }
        }
        let (frame, range) = enc.done();
        let mut dec = RangeDecoder::new(&frame);
        for &(kind, a, b) in &ops {
            match kind {
                0 => assert_eq!(dec.bit_logp(1 + b % 15), a % 2 == 1, "round {round}"),
                1 => assert_eq!(dec.icdf(&ICDF, 8), (a % 5) as usize, "round {round}"),
                2 => assert_eq!(dec.uint(2 + b % 100_000), a % (2 + b % 100_000)),
                3 => assert_eq!(dec.bits(1 + b % 25), a & ((1 << (1 + b % 25)) - 1)),
                _ => {
                    let ft = 2 + b % 1000;
                    let s = dec.decode(ft);
                    assert_eq!(s, a % ft, "round {round}");
                    dec.update(s, s + 1, ft);
                }
            }
        }
        assert_eq!(dec.range(), range, "round {round}: the final ranges agree");
        assert!(dec.tell() <= 200 * 8);
    }
}

#[test]
fn a_new_decoder_has_used_one_bit() {
    let dec = RangeDecoder::new(&[0x80, 0, 0]);
    assert_eq!(dec.tell(), 1);
    assert_eq!(dec.tell_frac(), 8);
}

#[test]
fn reads_zeros_past_the_end() {
    let mut dec = RangeDecoder::new(&[]);
    for _ in 0..100 {
        dec.bit_logp(1);
        dec.icdf(&ICDF, 8);
    }
    assert_eq!(dec.bits(8), 0);
}

#[test]
fn raw_bits_come_from_the_end_lowest_first() {
    let mut dec = RangeDecoder::new(&[0, 0, 0b1010_1100, 0b0110_0011]);
    assert_eq!(dec.bits(4), 0b0011);
    assert_eq!(dec.bits(4), 0b0110);
    assert_eq!(dec.bits(8), 0b1010_1100);
}

#[test]
fn an_out_of_range_value_is_flagged() {
    // A value is coded as its top 8 bits then raw bits; raw bits past the range give the top.
    // For 1001 values, the top 8 of 10 bits run to 250, and 250 then 3 is 1003.
    let mut enc = Encoder::new(8);
    enc.encode(250, 251, 251);
    enc.bits(3, 2);
    let (frame, _) = enc.done();
    let mut dec = RangeDecoder::new(&frame);
    assert_eq!(dec.uint(1001), 1000);
}

#[test]
fn skipping_to_the_end_counts_every_bit() {
    let mut dec = RangeDecoder::new(&[1, 2, 3, 4]);
    dec.skip_to_end();
    assert_eq!(dec.tell(), 32);
}
