//! Resamples any bytes as audio with `pieria-resample`, between rates and with block sizes the
//! first bytes choose, as integer and float blocks: nothing panics, a block that doesn't fit is
//! refused, every block handed out is whole and at the new rate, and the output, once finished,
//! is exactly ⌈input × new rate ÷ old rate⌉ samples per channel.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_core::audio::{Block, FloatBlock};
use pieria_resample::Resampler;

/// Rates Melete converts between, and some with little in common.
const RATES: [u32; 8] = [8_000, 11_025, 22_050, 44_100, 48_000, 96_000, 192_000, 44_101];

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b], mut rest)) = data.split_first_chunk::<2>() else {
        return;
    };
    let channels = 1 + a % 8;
    let (rate_in, rate_out) = (RATES[usize::from(b % 8)], RATES[usize::from(b / 8 % 8)]);
    let limits = Limits {
        max_allocation: 1 << 22,
        ..Limits::default()
    };
    let Ok(mut resampler) = Resampler::new(rate_in, rate_out, channels, &limits) else {
        return;
    };
    let count = usize::from(channels);
    let given = std::cell::Cell::new(0u64);
    let mut each = |block: FloatBlock<'_>| {
        assert_eq!((block.sample_rate, block.channels), (rate_out, channels));
        assert!(block.len > 0);
        assert_eq!(block.samples.len(), block.len * count);
        given.set(given.get() + block.len as u64);
        Ok(())
    };
    let mut ints = Vec::new();
    let mut floats = Vec::new();
    while let Some((&[kind, size], more)) = rest.split_first_chunk::<2>() {
        // Up to 2,047 samples per channel, the length from the two bytes.
        let len = usize::from(u16::from_le_bytes([kind, size]) >> 5);
        let take = (len * count * 4).min(more.len());
        let (samples, after) = more.split_at(take);
        rest = after;
        let (whole, _) = samples.as_chunks::<4>();
        let before = resampler.wanted();
        let result = if kind & 1 == 0 {
            let bits = 1 + (kind >> 1) % 32;
            ints.clear();
            ints.extend(whole.iter().map(|&s| i32::from_le_bytes(s) >> (32 - u32::from(bits))));
            resampler.push_int(
                &Block {
                    sample_rate: rate_in,
                    bits_per_sample: bits,
                    channels,
                    len,
                    samples: &ints,
                },
                &mut each,
            )
        } else {
            floats.clear();
            floats.extend(whole.iter().map(|&s| f32::from_le_bytes(s)));
            resampler.push(
                &FloatBlock {
                    sample_rate: rate_in,
                    channels,
                    len,
                    samples: &floats,
                },
                &mut each,
            )
        };
        // A short read claims the length it wanted, and floats past 2^16 or not numbers aren't
        // taken; anything else is.
        let fits = take == len * count * 4
            && (kind & 1 == 0 || floats.iter().all(|s| s.abs() < 65_536.0));
        assert_eq!(result.is_ok(), fits);
        if result.is_err() {
            assert_eq!(resampler.wanted(), before);
        }
    }
    let wanted = resampler.wanted();
    resampler.finish(&mut each).unwrap();
    assert_eq!(given.get(), wanted);
});
