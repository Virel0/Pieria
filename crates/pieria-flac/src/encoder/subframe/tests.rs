use super::*;
use crate::bits::Bits;
use crate::encoder::settings::Tools;
use crate::subframe::decode_subframe;

/// Plans and writes `x` at `depth` bits with level `level`'s tools, checks it decodes back
/// exactly and takes about the bits planned, and gives the plan.
fn round_trip(x: &[i32], depth: u32, level: u8) -> Plan {
    let mut analyzer = Analyzer::default();
    let mut residual = Vec::new();
    let plan = plan(x, depth, &Tools::level(level), &mut analyzer, &mut residual);
    let mut w = BitWriter::default();
    write(&mut w, x, &plan, &residual);
    w.align();
    let bytes = w.bytes();
    let actual = bytes.len() as u64 * 8;
    assert!(
        actual.abs_diff(plan.bits) < x.len() as u64 / 3 + 64,
        "{actual} {}",
        plan.bits
    );
    let mut back = vec![0i32; x.len()];
    decode_subframe(&mut Bits::new(bytes), &mut back, depth).unwrap();
    assert_eq!(back, x, "{:?}", plan.kind);
    plan
}

fn noise(n: usize, bits: u32, seed: u64) -> Vec<i32> {
    let mut s = seed | 1;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            ((s >> 32) as u32 as i32) >> (32 - bits)
        })
        .collect()
}

fn tone(n: usize, bits: u32) -> Vec<i32> {
    let top = f64::from((1u32 << (bits - 1)) - 1);
    let hiss = noise(n, 3, 5);
    (0..n)
        .map(|i| {
            let t = i as f64 / 44100.0;
            let v = 0.5 * top * (2.0 * std::f64::consts::PI * 440.0 * t).sin()
                + 0.2 * top * (2.0 * std::f64::consts::PI * 1234.0 * t).sin();
            v as i32 + hiss[i]
        })
        .collect()
}

#[test]
fn one_value_repeated_is_a_constant() {
    assert_eq!(round_trip(&[-7; 100], 16, 5).kind, Kind::Constant(-7));
    assert_eq!(round_trip(&[0; 4096], 24, 0).kind, Kind::Constant(0));
    assert_eq!(round_trip(&[5], 8, 8).kind, Kind::Constant(5));
}

#[test]
fn noise_at_full_scale_is_verbatim() {
    for bits in [8, 16, 24, 32] {
        assert_eq!(
            round_trip(&noise(4096, bits, 3), bits, 8).kind,
            Kind::Verbatim
        );
    }
}

#[test]
fn a_smooth_curve_takes_a_high_fixed_order() {
    let x: Vec<i32> = (0..4096).map(|i: i32| (i * i) / 64 - 100_000).collect();
    assert!(matches!(round_trip(&x, 20, 0).kind, Kind::Fixed(o) if o >= 2));
}

#[test]
fn tones_take_a_fixed_predictor_at_every_level() {
    for level in 0..=2 {
        for bits in [8, 16, 24] {
            let plan = round_trip(&tone(4096, bits), bits, level);
            assert!(
                matches!(plan.kind, Kind::Fixed(o) if o >= 1),
                "{:?}",
                plan.kind
            );
        }
    }
}

#[test]
fn tones_take_a_linear_predictor() {
    for bits in [8, 16, 24] {
        let plan = round_trip(&tone(4096, bits), bits, 5);
        assert!(
            matches!(plan.kind, Kind::Lpc(p) if p.order <= 12),
            "{:?}",
            plan.kind
        );
    }
    // Every level from 3 up.
    for level in 0..=8 {
        let plan = round_trip(&tone(4096, 16), 16, level);
        assert_eq!(
            matches!(plan.kind, Kind::Lpc(_)),
            level >= 3,
            "level {level}"
        );
    }
}

#[test]
fn low_bits_zero_in_every_sample_are_taken_off() {
    let x: Vec<i32> = tone(4096, 11).iter().map(|s| s * 32).collect();
    let plan = round_trip(&x, 16, 5);
    assert_eq!((plan.wasted, plan.depth), (5, 11));
    // A square wave of a single bit above them.
    let x: Vec<i32> = (0..1000)
        .map(|i| if i / 50 % 2 == 0 { 1 << 20 } else { -(1 << 20) })
        .collect();
    let plan = round_trip(&x, 24, 8);
    assert_eq!(plan.wasted, 20);
}

#[test]
fn full_scale_32_bit_samples_that_no_predictor_can_hold_are_verbatim() {
    let x: Vec<i32> = noise(300, 32, 9)
        .iter()
        .map(|&s| if s < 0 { i32::MIN } else { i32::MAX })
        .collect();
    assert_eq!(round_trip(&x, 32, 8).kind, Kind::Verbatim);
    // A side channel of 24-bit audio, 25 bits.
    let side: Vec<i32> = tone(2000, 24).iter().map(|s| s * 2 - 3).collect();
    round_trip(&side, 25, 8);
}

#[test]
fn blocks_of_a_few_samples() {
    for n in 1..=40 {
        for level in [0, 5, 8] {
            round_trip(&tone(n, 16), 16, level);
            round_trip(&noise(n, 12, n as u64), 12, level);
        }
    }
}
