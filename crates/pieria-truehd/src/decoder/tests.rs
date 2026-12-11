#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

//! Crafted access units, decoded. Each expected value is what ffmpeg's decoder made of the
//! same units, run as a black box (`docs/observations/truehd-decoding.md`, "Rederivation").

use super::*;
use crate::craft::{self, Bits, Restart};

/// Decodes `units` in turn: each one's samples, planar, or its error.
fn decode(units: &[Vec<u8>]) -> Vec<Result<Vec<i32>, Error>> {
    let mut decoder = Decoder::new();
    units
        .iter()
        .map(|u| {
            let (frame, used) = decoder.decode(u)?;
            assert_eq!(used, u.len());
            Ok(frame.block.samples.to_vec())
        })
        .collect()
}

/// Appends 8 samples of two channels at 24 bits without a codebook: `first + i` and
/// `-100 · i`, coded as their values plus 2^23.
fn plain_block(seg: &mut Bits, first: u64, last: bool) {
    for i in 0..8 {
        seg.put((1 << 23) + first + i, 24);
        seg.put((1 << 23) - 100 * i, 24);
    }
    seg.flag(last);
}

/// The planar samples `plain_block` codes, for blocks starting at `firsts`.
fn plain_samples(firsts: &[i32]) -> Vec<i32> {
    let first: Vec<i32> = firsts.iter().flat_map(|&f| f..f + 8).collect();
    let second: Vec<i32> = firsts
        .iter()
        .flat_map(|_| (0..8).map(|i| -100 * i))
        .collect();
    [first, second].concat()
}

/// A stereo unit with a restart header, the block header `header` and a plain block.
fn stereo(header: &str) -> Vec<u8> {
    let mut seg = craft::restart(Restart::default());
    seg.text(header);
    plain_block(&mut seg, 0, true);
    craft::unit(&seg, true)
}

#[test]
fn a_block_after_a_restart_takes_the_defaults() {
    // No presence bits, block size, matrices, shifts or steps; neither channel's parameters.
    let got = decode(&[stereo("0 0 0 0 0  0 0")]);
    assert_eq!(got[0].as_ref().unwrap(), &plain_samples(&[0]));
}

#[test]
fn new_presence_bits_apply_at_once_and_last_until_a_restart() {
    // Presence bits 0: the header holds only the channels' flags, in this block and the next.
    let mut seg = craft::restart(Restart::default());
    seg.text("1 00000000  0 0");
    plain_block(&mut seg, 0, false);
    seg.text("1 0  0 0");
    plain_block(&mut seg, 50, true);
    let first = craft::unit(&seg, true);
    // A restart header sets every presence bit again.
    let second = stereo("0 0 0 0 0  0 0");
    let got = decode(&[first]);
    assert_eq!(got[0].as_ref().unwrap(), &plain_samples(&[0, 50]));
    assert_eq!(decode(&[second])[0].as_ref().unwrap(), &plain_samples(&[0]));
    // A block header that reads presence bits 0 after a restart doesn't fill its segment.
    let mut seg = craft::restart(Restart::default());
    seg.text("0 0");
    plain_block(&mut seg, 0, true);
    let got = decode(&[craft::unit(&seg, true)]);
    assert!(matches!(got[0], Err(Error::Invalid { .. })));
}

/// A mono unit with a restart header around `body`.
fn mono(body: &Bits) -> Vec<u8> {
    let mut seg = craft::restart(Restart {
        max_channel: 0,
        ..Restart::default()
    });
    seg.append(body).flag(true);
    craft::unit_of(&seg, Some(craft::major_sync(1)))
}

#[test]
fn residuals_from_codebooks_lsbs_offsets_and_steps() {
    // Book 2, 5 LSBs, a step of 2^1 and an offset of −7: ((v · 2^4 + b) − 7) · 2.
    let mut b = Bits::default();
    b.text("0 0 0 0 1 0001  1 0 0 1")
        .signed(-7, 15)
        .put(2, 2)
        .put(5, 5);
    let codes = [("11", 0), ("10", 3), ("011", 15), ("001", 9), ("0101", 1)];
    let mut expected = Vec::new();
    for i in 0..8 {
        let (code, low) = codes[i % codes.len()];
        b.text(code).put(low, 4);
        let value = [0, -1, 1, -2, 2][i % codes.len()];
        expected.push(((value * 16 + low as i32) - 7) * 2);
    }
    // Book 3, 3 LSBs, no step: (v · 2^3 + b) − 4 + 0.
    let mut c = Bits::default();
    c.text("0 0 0 0 0  1 0 0 0").put(3, 2).put(3, 5);
    for i in 0..8 {
        c.text(["1", "011", "001"][i % 3]).put(i as u64, 3);
    }
    assert_eq!(decode(&[mono(&b)])[0].as_ref().unwrap(), &expected);
    let books: Vec<i32> = (0..8)
        .map(|i| [0, 1, -1][i % 3] * 8 + i as i32 - 4)
        .collect();
    assert_eq!(decode(&[mono(&c)])[0].as_ref().unwrap(), &books);
}

#[test]
fn filters_predict_from_past_samples_and_iir_inputs() {
    // A step of 2^1, 10 LSBs; FIR order 2 (shift 3, 4-bit coefficients 5 and −2, shifted up
    // by 1), IIR order 1 (coefficient 3 shifted up by 1) with a state of 6 · 2^2.
    let mut b = Bits::default();
    b.text("0 0 0 0 1 0001  1");
    b.text("1 0010 0011 00100 001")
        .signed(5, 4)
        .signed(-2, 4)
        .flag(false);
    b.text("1 0001 0011 00100 001").signed(3, 4);
    b.flag(true).put(4, 4).put(2, 4).signed(6, 4);
    b.text("0").put(0, 2).put(10, 5);
    let lows = [300u64, 17, 256, 511, 0, 128, 400, 3];
    for low in lows {
        b.put(low, 9);
    }
    let (fir, iir) = ([10i64, -4], [6i64]);
    let (mut samples, mut inputs) = ([0i64; 2], [24i64]);
    let mut expected = Vec::new();
    for low in lows {
        let residual = (low as i64 - 256) * 2;
        let sum = fir[0] * samples[0] + fir[1] * samples[1] + iir[0] * inputs[0];
        let prediction = sum >> 3;
        let sample = residual + (prediction >> 1 << 1);
        samples = [sample, samples[0]];
        inputs = [sample - prediction];
        expected.push(sample as i32);
    }
    let got = decode(&[mono(&b)]);
    assert_eq!(got[0].as_ref().unwrap(), &expected);
}

/// A unit with a restart header `restart`, the block header `header`, then 16 samples in two
/// blocks: for each, `bypass` bits (the sample's number, odd or even), then each channel's
/// `width` bits from `low`.
fn matrixed(restart: Restart, header: &str, bypass: u32, widths: &[u32]) -> Vec<u8> {
    let mut seg = craft::restart(restart);
    seg.text(header);
    for i in 0..16 {
        seg.put(i % 2, bypass);
        for (ch, &width) in widths.iter().enumerate() {
            seg.put(low(i, ch as u64, width), width);
        }
        if i == 7 {
            seg.text("0 0");
        }
    }
    seg.flag(true);
    craft::unit(&seg, true)
}

/// The bits a crafted sample `i` of channel `ch` codes.
fn low(i: u64, ch: u64, width: u32) -> u64 {
    (i * 37 + ch * 1000) % (1 << width)
}

/// The residual of `low` without a codebook, at a step of 2^`quant`.
fn residual(i: u64, ch: u64, width: u32, quant: u32) -> i64 {
    (low(i, ch, width) as i64 - (1 << (width - 1))) << quant
}

#[test]
fn matrices_with_dither_bypassed_bits_steps_and_output_shifts() {
    let restart = Restart {
        dither_shift: 2,
        seed: 0x41_2345,
        ..Restart::default()
    };
    // One matrix, of channel 1, 6 fractional bits, bypassed bits: 1.5 · ch0 − 0.25 · ch1 + 1 ·
    // dither A. Output shifts 1 and 0; quantisation steps of 2^0 and 2^2; 12 LSBs for both
    // channels.
    let header = "0 0 1 0001  0001 0110 1  1 01100000  1 11110000  1 01000000  0 \
                  1 0001 0000  1 0000 0010  1 0 0 0 00 01100  1 0 0 0 00 01100";
    let got = decode(&[matrixed(restart, header, 1, &[12, 10])]);
    let mut seed = 0x41_2345;
    let mut expected = vec![0; 32];
    for i in 0..16 {
        let (a, _) = noise::dither(&mut seed);
        let (ch0, ch1) = (residual(i, 0, 12, 0), residual(i, 1, 10, 2));
        let sum = 24576 * ch0 - 4096 * ch1 + 16384 * i64::from(a << 2);
        let matrixed = ((sum >> 14) >> 2 << 2) + (i as i64 % 2);
        expected[i as usize] = (ch0 << 1) as i32;
        expected[16 + i as usize] = matrixed as i32;
    }
    assert_eq!(got[0].as_ref().unwrap(), &expected);
}

#[test]
fn matrices_with_noise() {
    let restart = Restart {
        sync: 0x31EB,
        seed: 0x12_3456,
        ..Restart::default()
    };
    // Two matrices, no bypassed bits: ch0 = ch0 + 0.5 · ch1 with a noise shift of 3, then
    // ch1 = ch1 − ch0 with a noise shift of 1. 12 LSBs for both channels.
    let header = "0 0 1 0010  0000 0001 0  1 010  1 001  0011  \
                  0001 0000 0  1 11  1 01  0001  0 0  1 0 0 0 00 01100  1 0 0 0 00 01100";
    let got = decode(&[matrixed(restart, header, 0, &[12, 12])]);
    let mut seed = 0x12_3456;
    let mut noise = [0; MAX_NOISE];
    noise::fill(&mut seed, &mut noise, 64);
    let mut expected = vec![0; 32];
    for i in 0..16 {
        let (mut ch0, mut ch1) = (residual(i, 0, 12, 0), residual(i, 1, 12, 0));
        let t = |k: usize| i64::from(noise[noise::index(k, 2, i as usize, 64)]);
        ch0 = (16384 * ch0 + 8192 * ch1 + (t(0) << 10)) >> 14;
        ch1 = (-16384 * ch0 + 16384 * ch1 + (t(1) << 8)) >> 14;
        expected[i as usize] = ch0 as i32;
        expected[16 + i as usize] = ch1 as i32;
    }
    assert_eq!(got[0].as_ref().unwrap(), &expected);
}

#[test]
fn the_terminator_drops_the_samples_it_says_were_added() {
    let mut seg = craft::restart(Restart::default());
    seg.text("0 0 0 0 0  0 0");
    plain_block(&mut seg, 0, true);
    seg.put(0, (16 - seg.0.len() % 16) as u32 % 16);
    seg.put(0x348D3, 18).flag(true).put(3, 13);
    let got = decode(&[craft::unit(&seg, true)]);
    let all = plain_samples(&[0]);
    let kept: Vec<i32> = [&all[..5], &all[8..13]].concat();
    assert_eq!(got[0].as_ref().unwrap(), &kept);
}

#[test]
fn after_damage_units_are_refused_until_a_restart_header() {
    let good = stereo("0 0 0 0 0  0 0");
    let mut seg = Bits::default();
    seg.flag(false);
    plain_block(&mut seg, 9, true);
    let minor = craft::unit(&seg, false);
    let mut damaged = minor.clone();
    let at = damaged.len() - 5;
    damaged[at] ^= 0x01;
    let got = decode(&[
        good.clone(),
        minor.clone(),
        damaged,
        minor.clone(),
        good.clone(),
        minor,
    ]);
    assert!(got[0].is_ok() && got[1].is_ok());
    assert!(
        matches!(got[2], Err(Error::Invalid { .. })),
        "the segment's checks"
    );
    assert!(
        matches!(got[3], Err(Error::Invalid { .. })),
        "no restart header since"
    );
    assert_eq!(got[4].as_ref().unwrap(), &plain_samples(&[0]));
    assert_eq!(got[5].as_ref().unwrap(), &plain_samples(&[9]));
}

#[test]
fn a_restart_header_checks_the_samples_since_the_last() {
    let mut check = LosslessCheck::default();
    let samples = plain_samples(&[0]);
    check.add(0, &samples[..8]);
    check.add(1, &samples[8..]);
    let with = |value: u8| {
        let mut seg = craft::restart(Restart {
            check: value,
            ..Restart::default()
        });
        seg.text("0 0 0 0 0  0 0");
        plain_block(&mut seg, 0, true);
        craft::unit(&seg, true)
    };
    // The first restart header has nothing to check.
    let right = decode(&[with(0x55), with(check.value())]);
    assert!(right.iter().all(Result::is_ok));
    let wrong = decode(&[with(0x55), with(check.value() ^ 1), with(check.value())]);
    assert!(wrong[0].is_ok() && wrong[1].is_err() && wrong[2].is_ok());
    assert_eq!(wrong[2], right[1]);
}

#[test]
fn refuses_forms_ffmpeg_refuses_or_that_were_never_observed() {
    let invalid = [
        "0 1 000000100  0 0 0  0 0",                // a block of 4 samples
        "0 0 0 0 1 0010 0000  1 0 0 0 01 00001  0", // a step above a codebook's LSBs
        "0 0 0 0 0  1 1 0001 0000 00010 000 01 1 0000 0000 0 0 00 11000  0", // an FIR state
        "0 0 0 0 0  1 0 1 0101 0000 00010 000 01 01 01 01 01 0 0 00 11000  0", // IIR order 5
    ];
    for header in invalid {
        let got = decode(&[stereo(header)]);
        assert!(
            matches!(got[0], Err(Error::Invalid { .. })),
            "{header}: {got:?}"
        );
    }
    // ffmpeg decodes these, but no stream was seen to use them. They come from block headers,
    // so they are refused as damage, not as forms that end a stream.
    let negative_shift = stereo("0 0 0 1 1111 0000  0 0  0");
    let mut lsbs = Bits::default();
    lsbs.text("0 0 0 0 0  1 0 0 0 00 11001");
    for i in 0..8 {
        lsbs.put(i, 25);
    }
    for unit in [negative_shift, mono(&lsbs)] {
        let got = decode(&[unit]);
        assert!(matches!(got[0], Err(Error::Invalid { .. })), "{got:?}");
    }
}

#[test]
fn the_channel_assignment_puts_each_matrix_channel_in_its_place() {
    // Matrix channel 0 goes to place 1 and channel 1 to place 0: ffmpeg gave the second coded
    // channel first.
    let mut seg = craft::restart(Restart {
        assignment: Some([1, 0, 0, 0, 0, 0, 0, 0]),
        ..Restart::default()
    });
    seg.text("0 0 0 0 0  0 0");
    plain_block(&mut seg, 0, true);
    let got = decode(&[craft::unit(&seg, true)]);
    let coded = plain_samples(&[0]);
    assert_eq!(
        got[0].as_ref().unwrap(),
        &[&coded[8..], &coded[..8]].concat()
    );
}

/// Two units with restart headers, the second's lossless check `check`, each block header
/// `header` and a plain block from `first`.
fn checked(restart: Restart, header: &str, first: u64, check: u8) -> Vec<Result<Vec<i32>, Error>> {
    let unit = |check| {
        let mut seg = craft::restart(Restart { check, ..restart });
        seg.text(header);
        plain_block(&mut seg, first, true);
        craft::unit(&seg, true)
    };
    decode(&[unit(0x55), unit(check)])
}

#[test]
fn the_lossless_check_numbers_channels_by_matrix_channel() {
    // With the assignment swapped, ffmpeg calculated 0xC3 and reported a check of 0xE1, which
    // numbering by place gives, as failed.
    let swapped = Restart {
        assignment: Some([1, 0, 0, 0, 0, 0, 0, 0]),
        ..Restart::default()
    };
    let header = "0 0 0 0 0  0 0";
    assert!(checked(swapped, header, 0, 0xC3)[1].is_ok());
    assert!(checked(swapped, header, 0, 0xE1)[1].is_err());
}

#[test]
fn the_lossless_check_takes_the_samples_after_the_output_shift() {
    // Channel 0 shifted up by 1: ffmpeg calculated 0xD3 and reported 0xCB, the check of the
    // samples before the shift, as failed.
    let header = "0 0 0 1 0001 0000  0  0 0";
    let right = checked(Restart::default(), header, 1, 0xD3);
    assert!(right[1].is_ok());
    assert_eq!(
        &right[1].as_ref().unwrap()[..8],
        &[2, 4, 6, 8, 10, 12, 14, 16]
    );
    assert!(checked(Restart::default(), header, 1, 0xCB)[1].is_err());
}

#[test]
fn filter_history_carries_on_through_a_restart_header() {
    // An FIR filter of order 1 and coefficient 1 on channel 0: a unit of residuals 5, then
    // after a restart header the same filter and residuals 0. ffmpeg went on from 40.
    let unit = |step: u64, check: u8| {
        let mut seg = craft::restart(Restart {
            check,
            ..Restart::default()
        });
        seg.text("0 0 0 0 0  1 1 0001 0000 00010 000 01 0  0 0 00 11000  0");
        for _ in 0..8 {
            seg.put((1 << 23) + step, 24).put(1 << 23, 24);
        }
        seg.flag(true);
        craft::unit(&seg, true)
    };
    let first: Vec<i32> = (1..=8).map(|i| 5 * i).collect();
    let mut check = LosslessCheck::default();
    check.add(0, &first);
    check.add(1, &[0; 8]);
    let got = decode(&[unit(5, 0), unit(0, check.value())]);
    assert_eq!(got[0].as_ref().unwrap()[..8], first);
    assert_eq!(got[1].as_ref().unwrap()[..8], [40; 8]);
}

#[test]
fn the_dither_register_runs_on_across_units() {
    // Channel 1 = dither A, in a unit with a restart header and one without.
    let seed = 0x41_2345;
    let mut first = craft::restart(Restart {
        seed,
        ..Restart::default()
    });
    first.text("0 0 1 0001  0001 0000 0  0 0 1 01 0  0 0  0 0");
    let mut second = Bits::default();
    second.flag(false);
    for seg in [&mut first, &mut second] {
        for _ in 0..8 {
            seg.put(1 << 23, 24).put(1 << 23, 24);
        }
        seg.flag(true);
    }
    let got = decode(&[craft::unit(&first, true), craft::unit(&second, false)]);
    let dither: Vec<i32> = [&got[0], &got[1]]
        .iter()
        .flat_map(|g| g.as_ref().unwrap()[8..].to_vec())
        .collect();
    let mut r = seed as u32;
    let model: Vec<i32> = (0..16).map(|_| noise::dither(&mut r).0).collect();
    assert_eq!(dither, model);
    // As ffmpeg gave them.
    assert_eq!(dither[6..10], [-79, 11, -40, 21]);
}

#[test]
fn noise_runs_on_across_units_drawing_a_power_of_two_for_the_rate() {
    // Channel 1 = noise · 2^8 (a noise shift of 15) in two units at 48, 96 and 192 kHz, each
    // one block of a whole unit: ffmpeg's output fitted 64, 128 and 256 values a unit.
    for (rate, frame, count) in [(0, 40usize, 64usize), (1, 80, 128), (2, 160, 256)] {
        let seed = 0x12_3456;
        let mut first = craft::restart(Restart {
            sync: 0x31EB,
            seed,
            ..Restart::default()
        });
        first.text("0 1").put(frame as u64, 9);
        first.text("1 0001  0001 0000 0  0 0  1111  0 0  0 0");
        let mut second = Bits::default();
        second.flag(false);
        for seg in [&mut first, &mut second] {
            for _ in 0..frame {
                seg.put(1 << 23, 24).put(1 << 23, 24);
            }
            seg.flag(true);
        }
        let sync = craft::Sync {
            rate,
            ..craft::Sync::two(2)
        };
        let units = [
            craft::unit_of(&first, Some(sync.bytes())),
            craft::unit(&second, false),
        ];
        let got = decode(&units);
        let mut r = seed as u32;
        let mut values = [0; MAX_NOISE];
        for unit in &got {
            noise::fill(&mut r, &mut values, count);
            let expected: Vec<i32> = (0..frame)
                .map(|i| values[(1 + 3 * i) % count] << 8)
                .collect();
            assert_eq!(
                unit.as_ref().unwrap()[frame..],
                expected,
                "rate code {rate}"
            );
        }
    }
}

#[test]
fn a_coded_sample_outside_24_bits_is_damage_even_if_a_matrix_brings_it_back() {
    // Channel 0: 24 LSBs of all ones and an offset of 5, 2^23 + 4; then halved by a matrix.
    let mut seg = craft::restart(Restart::default());
    seg.text("0 0 1 0001  0000 0001 0  1 001 0 0 0  0 0");
    seg.text("1 0 0 1")
        .signed(5, 15)
        .put(0, 2)
        .put(24, 5)
        .text("0");
    for _ in 0..8 {
        seg.put((1 << 24) - 1, 24).put(1 << 23, 24);
    }
    seg.flag(true);
    let got = decode(&[craft::unit(&seg, true)]);
    assert!(matches!(got[0], Err(Error::Invalid { .. })), "{got:?}");
}
