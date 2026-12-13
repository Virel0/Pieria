#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::craft::Bits;

fn restart(dither: bool) -> Restart {
    Restart {
        dither,
        min_channel: 0,
        max_channel: 1,
        max_matrix_channel: 1,
        dither_shift: 0,
        seed: 0,
        lossless_check: 0,
        assignment: [0; MAX_CHANNELS],
    }
}

fn read_bits(bits: &str, dither: bool) -> Result<Matrices, Error> {
    let mut b = Bits::default();
    b.text(bits);
    let data = b.bytes();
    read(&mut BitReader::new(&data), &restart(dither))
}

#[test]
fn reads_both_forms() {
    // With dither: two channels and two dither inputs, no noise shift. A matrix of channel 1,
    // 2 fractional bits, bypassed bits: −0.75 · ch0, nothing of ch1, 1 · dither B.
    let m = read_bits("0001  0001 0010 1  1 1101 0 0 1 0100", true).unwrap();
    assert_eq!(m.count, 1);
    let first = m.list[0];
    assert_eq!(
        (first.channel, first.bypass, first.noise_shift),
        (1, true, 0)
    );
    assert_eq!(&first.coefs[..4], &[-3 << 12, 0, 0, 1 << 14]);
    // With noise: two channels, then a 4-bit noise shift.
    let m = read_bits(
        "0010  0000 0000 0 1 01 0 1001  0001 1110 0 0 1 0111111111111111 0000",
        false,
    )
    .unwrap();
    assert_eq!(m.used().len(), 2);
    assert_eq!((m.list[0].coefs[0], m.list[0].noise_shift), (1 << 14, 9));
    assert_eq!(m.list[1].coefs[..2], [0, (1 << 15) - 1]);
}

#[test]
fn refuses_a_channel_out_of_range_and_more_than_14_fractional_bits() {
    assert!(read_bits("0001  0010 0000 0 0 0 0 0", true).is_err());
    assert!(read_bits("0001  0000 1111 0 0 0 0 0", true).is_err());
}

/// Applying matrices as their definition reads: a sample at a time, each matrix in turn.
#[allow(
    clippy::needless_range_loop,
    reason = "indexed as the definition reads, to compare with"
)]
fn apply_by_samples(
    matrices: &Matrices,
    channels: &mut [[i32; MAX_FRAME]; MAX_CHANNELS],
    (from, to): (usize, usize),
    inputs: &Inputs<'_>,
    seed: &mut u32,
) -> Result<(), Error> {
    let restart = inputs.restart;
    let width = restart.max_matrix_channel + 1;
    for i in from..to {
        let dither = if restart.dither {
            let (a, b) = noise::dither(seed);
            [a << restart.dither_shift, b << restart.dither_shift]
        } else {
            [0, 0]
        };
        for (k, m) in matrices.used().iter().enumerate() {
            let mut sum = 0i64;
            for c in 0..width {
                sum += i64::from(m.coefs[c]) * i64::from(channels[c][i]);
            }
            for (j, d) in dither.iter().enumerate() {
                sum += i64::from(m.coefs[width + j]) * i64::from(*d);
            }
            if m.noise_shift > 0 {
                let t = inputs.noise[noise::index(k, matrices.count, i, inputs.noise_len)];
                sum += i64::from(t) << (m.noise_shift + 7);
            }
            let q = inputs.quant[m.channel];
            let value = ((sum >> FRACTION) >> q << q) + i64::from((inputs.bypass[i] >> k) & 1);
            channels[m.channel][i] = i32::try_from(value)
                .map_err(|_| invalid("a TrueHD matrix whose sum runs past 32 bits"))?;
        }
    }
    Ok(())
}

#[test]
fn applies_matrix_by_matrix_as_sample_by_sample() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut outcomes = [0; 2];
    for round in 0..400 {
        let dither = round % 2 == 0;
        let width = 1 + (next() % 8) as usize;
        let restart = Restart {
            dither,
            max_channel: width - 1,
            max_matrix_channel: width - 1,
            dither_shift: (next() % 4) as u32,
            ..restart(dither)
        };
        let mut matrices = Matrices {
            count: (next() % 9) as usize,
            ..Matrices::default()
        };
        for m in matrices.list.iter_mut().take(matrices.count) {
            m.channel = (next() % width as u64) as usize;
            m.bypass = next() % 2 == 0;
            for coef in m.coefs.iter_mut().take(width + 2) {
                // Zero half the time, as real matrices leave most coefficients out.
                if next() % 2 == 0 {
                    *coef = (next() % (1 << 16)) as i32 - (1 << 15);
                }
            }
            if !dither && next() % 2 == 0 {
                m.noise_shift = (next() % 16) as u32;
            }
        }
        let mut channels = [[0i32; MAX_FRAME]; MAX_CHANNELS];
        // Samples of up to 24 bits, and now and then of 31, which may overflow a sum.
        let bits = if round % 25 == 0 { 31 } else { 24 };
        for c in channels.iter_mut().take(width) {
            for s in c.iter_mut() {
                *s = (next() % (1 << bits)) as i32 - (1 << (bits - 1));
            }
        }
        let mut quant = [0u32; MAX_CHANNELS];
        quant.iter_mut().for_each(|q| *q = (next() % 6) as u32);
        let mut bypass = [0u16; MAX_FRAME];
        bypass.iter_mut().for_each(|b| *b = next() as u16);
        let mut table = [0i32; noise::MAX_NOISE];
        table
            .iter_mut()
            .for_each(|t| *t = (next() % 256) as i32 - 128);
        let inputs = Inputs {
            restart: &restart,
            quant: &quant,
            bypass: &bypass,
            noise: &table,
            noise_len: 64,
        };
        let from = (next() % 40) as usize;
        let range = (from, from + 8 + (next() % 33) as usize);
        let seed = (next() % (1 << 23)) as u32;
        let (mut a, mut b) = (channels, channels);
        let (mut seed_a, mut seed_b) = (seed, seed);
        let got = apply(&matrices, &mut a, range, &inputs, &mut seed_a);
        let expected = apply_by_samples(&matrices, &mut b, range, &inputs, &mut seed_b);
        assert_eq!(got, expected, "round {round}");
        outcomes[usize::from(expected.is_ok())] += 1;
        if expected.is_ok() {
            assert_eq!(a, b, "round {round}");
            assert_eq!(seed_a, seed_b, "round {round}");
        }
    }
    // Both sums that fit and sums that don't were met.
    assert!(outcomes.iter().all(|&n| n > 0), "{outcomes:?}");
}
