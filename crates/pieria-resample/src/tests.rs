use std::f64::consts::PI;

use super::*;

/// Resamples `input` (planar, `channels` channels) from `rate_in` to `rate_out`, handing it over
/// in blocks of `block` samples per channel; the output, planar, and the size of each block.
fn resample(
    input: &[f32],
    channels: u8,
    rate_in: u32,
    rate_out: u32,
    block: usize,
) -> (Vec<f32>, Vec<usize>) {
    let count = usize::from(channels);
    let len = input.len() / count;
    let mut resampler = Resampler::new(rate_in, rate_out, channels, &Limits::default()).unwrap();
    let mut parts: Vec<Vec<f32>> = vec![Vec::new(); count];
    let mut sizes = Vec::new();
    let mut each = |out: FloatBlock<'_>| {
        assert_eq!((out.sample_rate, out.channels), (rate_out, channels));
        for (c, part) in parts.iter_mut().enumerate() {
            part.extend(out.channel(c).unwrap());
        }
        sizes.push(out.len);
        Ok(())
    };
    let mut start = 0;
    let mut samples = Vec::new();
    while start < len {
        let n = block.min(len - start);
        samples.clear();
        for c in 0..count {
            samples.extend(&input[c * len + start..c * len + start + n]);
        }
        let block = FloatBlock {
            sample_rate: rate_in,
            channels,
            len: n,
            samples: &samples,
        };
        resampler.push(&block, &mut each).unwrap();
        start += n;
    }
    resampler.finish(&mut each).unwrap();
    (parts.concat(), sizes)
}

/// `seconds` of a sine at `frequency` Hz and 0.5 of full scale, sampled at `rate`.
fn sine(rate: u32, frequency: f64, samples: usize) -> Vec<f32> {
    (0..samples)
        .map(|n| (0.5 * (2.0 * PI * frequency * n as f64 / f64::from(rate)).sin()) as f32)
        .collect()
}

#[test]
fn the_output_lasts_as_long_as_the_input() {
    // ⌈n × out ÷ in⌉, as ffmpeg's aresample gives.
    for (rate_in, rate_out) in [
        (44_100, 48_000),
        (48_000, 44_100),
        (48_000, 8_000),
        (96_000, 48_000),
    ] {
        for len in [0usize, 1, 7, 1000, 1013, 4410, 30_000] {
            let input = vec![0.25f32; len * 2];
            let (output, _) = resample(&input, 2, rate_in, rate_out, 333);
            let wanted = (len as u64 * u64::from(rate_out)).div_ceil(u64::from(rate_in));
            assert_eq!(
                output.len() as u64,
                wanted * 2,
                "{len} at {rate_in} to {rate_out}"
            );
        }
    }
}

#[test]
fn a_sine_comes_out_in_time_and_in_tune() {
    for (rate_in, rate_out, frequency) in [
        (44_100, 48_000, 1_000.0),
        (44_100, 48_000, 19_000.0),
        (48_000, 44_100, 10_000.0),
        (96_000, 48_000, 20_000.0),
        (48_000, 8_000, 3_500.0),
    ] {
        let input = sine(rate_in, frequency, rate_in as usize);
        let (output, _) = resample(&input, 1, rate_in, rate_out, 4096);
        let expected = sine(rate_out, frequency, output.len());
        // Away from the ends, where the input starts and stops abruptly.
        let middle = output.len() / 4..output.len() * 3 / 4;
        let worst = output[middle.clone()]
            .iter()
            .zip(&expected[middle])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(
            worst < 1e-5,
            "{frequency} Hz, {rate_in} to {rate_out}: off by {worst}"
        );
    }
}

#[test]
fn what_lies_above_the_new_rate_is_filtered_out() {
    // 4.4 kHz can't be held at 8 kHz; it mustn't fold down to 3.6 kHz.
    let input = sine(48_000, 4_400.0, 48_000);
    let (output, _) = resample(&input, 1, 48_000, 8_000, 4096);
    let middle = &output[output.len() / 4..output.len() * 3 / 4];
    let power = middle.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / middle.len() as f64;
    assert!(10.0 * power.log10() < -120.0, "{power}");
}

#[test]
fn block_sizes_change_nothing() {
    let input: Vec<f32> = (0..20_000)
        .map(|n| ((n as f32) * 0.37).sin() * 0.3)
        .collect();
    let (reference, _) = resample(&input, 2, 44_100, 48_000, 20_000);
    for block in [1, 147, 1000, 4096] {
        assert_eq!(
            resample(&input, 2, 44_100, 48_000, block).0,
            reference,
            "{block}"
        );
    }
}

#[test]
fn channels_stay_apart() {
    let mut input = sine(48_000, 1_000.0, 9_600);
    input.extend(vec![0.0; 9_600]);
    let (output, _) = resample(&input, 2, 48_000, 44_100, 1000);
    let (left, right) = output.split_at(output.len() / 2);
    assert!(left.iter().any(|&s| s.abs() > 0.4));
    assert!(right.iter().all(|&s| s == 0.0));
}

#[test]
fn integer_blocks_resample_as_floats_do() {
    let ints: Vec<i32> = (0..10_000)
        .map(|n| ((n * 7919) % 65_536) - 32_768)
        .collect();
    let floats: Vec<f32> = ints.iter().map(|&s| s as f32 / 32_768.0).collect();
    let mut by_int = Vec::new();
    let mut resampler = Resampler::new(44_100, 48_000, 1, &Limits::default()).unwrap();
    let mut each = |out: FloatBlock<'_>| {
        by_int.extend_from_slice(out.samples);
        Ok(())
    };
    for chunk in ints.chunks(3000) {
        let block = Block {
            sample_rate: 44_100,
            bits_per_sample: 16,
            channels: 1,
            len: chunk.len(),
            samples: chunk,
        };
        resampler.push_int(&block, &mut each).unwrap();
    }
    resampler.finish(&mut each).unwrap();
    assert_eq!(by_int, resample(&floats, 1, 44_100, 48_000, 3000).0);
}

#[test]
fn blocks_that_dont_fit_are_refused() {
    let mut resampler = Resampler::new(48_000, 44_100, 2, &Limits::default()).unwrap();
    let samples = [0.0f32; 8];
    let mut each = |_: FloatBlock<'_>| Ok(());
    let block = |sample_rate, channels, len| FloatBlock {
        sample_rate,
        channels,
        len,
        samples: &samples,
    };
    assert!(resampler.push(&block(44_100, 2, 4), &mut each).is_err());
    assert!(resampler.push(&block(48_000, 1, 4), &mut each).is_err());
    assert!(resampler.push(&block(48_000, 2, 5), &mut each).is_err());
    // rubato panics on samples that aren't numbers, or whose sums overflow.
    for bad in [f32::NAN, f32::INFINITY, -65_536.0, 3e38] {
        let samples = [0.0, bad, 0.0, 0.0];
        let block = FloatBlock {
            samples: &samples,
            ..block(48_000, 2, 2)
        };
        assert!(matches!(
            resampler.push(&block, &mut each),
            Err(Error::Invalid { .. })
        ));
    }
    assert!(resampler.push(&block(48_000, 2, 4), &mut each).is_ok());
    assert_eq!(resampler.wanted(), 4);
}

#[test]
fn rates_out_of_reach_are_refused() {
    let limits = Limits::default();
    let unsupported = |r: Result<Resampler, Error>| matches!(r, Err(Error::Unsupported { .. }));
    assert!(unsupported(Resampler::new(0, 48_000, 2, &limits)));
    assert!(unsupported(Resampler::new(48_000, 0, 2, &limits)));
    assert!(unsupported(Resampler::new(48_000, 44_100, 0, &limits)));
    // Rates with nothing in common need blocks of whole seconds.
    let small = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    let far = Resampler::new(2_822_400, 44_101, 8, &small);
    assert!(matches!(far, Err(Error::TooLarge { .. })));
    assert!(Resampler::new(44_100, 48_000, 8, &small).is_ok());
}

#[test]
fn a_resampler_started_whole_blocks_in_hands_out_the_same_samples_after_its_first_block() {
    for (rate_in, rate_out) in [(50_000, 48_000), (44_100, 48_000), (96_000, 48_000)] {
        let (block_in, block_out) = Resampler::blocks(rate_in, rate_out);
        let made = Resampler::new(rate_in, rate_out, 1, &Limits::default()).unwrap();
        assert_eq!(
            (made.chunk_in, made.chunk_out),
            (block_in as usize, block_out as usize)
        );
        let input: Vec<f32> = (0..block_in as usize * 12)
            .map(|n| ((n as f32) * 0.011).sin() * 0.4 + ((n as f32) * 0.37).cos() * 0.1)
            .collect();
        let (whole, _) = resample(&input, 1, rate_in, rate_out, 1000);
        let (k, block_out) = (5, block_out as usize);
        let (later, _) = resample(&input[k * block_in as usize..], 1, rate_in, rate_out, 777);
        let at = k * block_out;
        assert_eq!(
            later[block_out..],
            whole[at + block_out..at + later.len()],
            "{rate_in} to {rate_out}"
        );
        // The first block, without the one before it, differs.
        assert_ne!(later[..block_out], whole[at..at + block_out]);
    }
}
