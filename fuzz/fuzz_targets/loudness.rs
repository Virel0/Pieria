//! Measures any bytes as audio with `pieria-loudness`, at a rate, layout and block sizes the
//! first bytes choose, as integer and float blocks: nothing panics, a block that doesn't fit is
//! refused without changing what was measured, and every value measured is a finite number in
//! its range, the true peak never below the sample peak nor further above it than the
//! true-peak filters can reach. A second meter fed the same audio as float blocks, each cut in
//! two where the bytes say, measures exactly the same.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_core::audio::{Block, FloatBlock};
use pieria_loudness::{Loudness, Meter, ReplayGain, Role};

/// Sample rates from the lowest the meter takes to above 192 kHz, where true peaks stop being
/// oversampled.
const RATES: [u32; 8] = [18, 8_000, 11_025, 44_100, 48_000, 96_000, 192_000, 384_000];

/// How far above the sample peak the true-peak filters can reach at most, in dB: their taps'
/// absolute sums, 3.49 and 1.59, times the 1.125 a parabola through the top can add.
const MOST_OVER_SAMPLES: f64 = 16.0;

fn check(l: &Loudness) {
    if let Some(i) = l.integrated {
        assert!(i.is_finite() && i > -70.0, "{l:?}");
    }
    if let Some(r) = l.range {
        assert!(r.is_finite() && r >= 0.0, "{l:?}");
    }
    assert!(l.true_peak.is_none_or(f64::is_finite), "{l:?}");
    assert!(l.sample_peak.is_none_or(f64::is_finite), "{l:?}");
    assert_eq!(l.true_peak.is_some(), l.sample_peak.is_some(), "{l:?}");
    if let (Some(t), Some(s)) = (l.true_peak, l.sample_peak) {
        assert!(t >= s && t <= s + MOST_OVER_SAMPLES, "{l:?}");
    }
    if let Some(gain) = ReplayGain::of(l) {
        assert!(gain.gain_db.is_finite() && gain.peak > 0.0, "{l:?}");
    }
}

/// Feeds `len` samples a channel of `planar` to `meter` as two float blocks, cut after `cut`.
fn feed_in_two(
    meter: &mut Meter,
    rate: u32,
    channels: usize,
    planar: &[f32],
    len: usize,
    cut: usize,
) {
    let mut part = Vec::new();
    for (from, to) in [(0, cut), (cut, len)] {
        part.clear();
        for c in 0..channels {
            part.extend_from_slice(&planar[c * len + from..c * len + to]);
        }
        let block = FloatBlock {
            sample_rate: rate,
            channels: channels as u8,
            len: to - from,
            samples: &part,
        };
        assert!(meter.add_float(&block).is_ok());
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c], mut rest)) = data.split_first_chunk::<3>() else {
        return;
    };
    let channels = 1 + usize::from(a % 8);
    let roles: Vec<Role> = (0..channels)
        .map(|i| match ((b >> i) & 1) + ((c >> i) & 1) {
            0 => Role::Front,
            1 => Role::Surround,
            _ => Role::Excluded,
        })
        .collect();
    let rate = RATES[usize::from(c >> 5)];
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 1 << 12,
        ..Limits::default()
    };
    let Ok(mut meter) = Meter::new(rate, &roles, &limits) else {
        return;
    };
    let Ok(mut twin) = Meter::new(rate, &roles, &limits) else {
        panic!("a meter made once but not twice");
    };
    let mut planar = Vec::new();
    let mut fed = 0u64;
    let mut ints = Vec::new();
    let mut floats = Vec::new();
    while let Some((&[kind, size], more)) = rest.split_first_chunk::<2>() {
        // A block of up to 2,047 samples per channel, its length from the two bytes.
        let len = usize::from(u16::from_le_bytes([kind, size]) >> 5);
        let bytes = len * channels * 4;
        let take = bytes.min(more.len());
        let (samples, after) = more.split_at(take);
        rest = after;
        // A short read claims the length it wanted, so the meter must refuse it.
        let (whole, _) = samples.as_chunks::<4>();
        let before = meter.loudness();
        planar.clear();
        let result = if kind & 1 == 0 {
            let bits = 1 + (kind >> 1) % 32;
            ints.clear();
            ints.extend(
                whole
                    .iter()
                    .map(|&s| i32::from_le_bytes(s) >> (32 - u32::from(bits))),
            );
            let block = Block {
                sample_rate: rate,
                bits_per_sample: bits,
                channels: channels as u8,
                len,
                samples: &ints,
            };
            for c in 0..channels {
                planar.extend(block.channel_f32(c).into_iter().flatten());
            }
            meter.add(&block)
        } else {
            floats.clear();
            floats.extend(whole.iter().map(|&s| f32::from_le_bytes(s)));
            meter.add_float(&FloatBlock {
                sample_rate: rate,
                channels: channels as u8,
                len,
                samples: &floats,
            })
        };
        if kind & 1 == 1 {
            planar.extend(floats.iter().take(len * channels));
        }
        match result {
            Ok(()) => {
                fed += len as u64;
                let cut = usize::from(size) % (len + 1);
                feed_in_two(&mut twin, rate, channels, &planar, len, cut);
                assert_eq!(twin.loudness(), meter.loudness());
            }
            Err(_) => assert_eq!(meter.loudness(), before),
        }
        let measured = meter.loudness();
        assert_eq!(measured.samples, fed);
        check(&measured);
    }
    check(&Meter::album([&meter, &meter]));
});
