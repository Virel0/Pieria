//! Measures any bytes as audio with `pieria-loudness`, at a rate, layout and block sizes the
//! first bytes choose, as integer and float blocks: nothing panics, a block that doesn't fit is
//! refused without changing what was measured, and every value measured is a finite number in
//! its range, the true peak never below the sample peak.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_core::audio::{Block, FloatBlock};
use pieria_loudness::{Loudness, Meter, ReplayGain, Role};

/// Sample rates from the lowest the meter takes to above 192 kHz, where true peaks stop being
/// oversampled.
const RATES: [u32; 8] = [18, 8_000, 11_025, 44_100, 48_000, 96_000, 192_000, 384_000];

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
        assert!(t >= s, "{l:?}");
    }
    if let Some(gain) = ReplayGain::of(l) {
        assert!(gain.gain_db.is_finite() && gain.peak > 0.0, "{l:?}");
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
        let result = if kind & 1 == 0 {
            let bits = 1 + (kind >> 1) % 32;
            ints.clear();
            ints.extend(whole.iter().map(|&s| i32::from_le_bytes(s) >> (32 - u32::from(bits))));
            meter.add(&Block {
                sample_rate: rate,
                bits_per_sample: bits,
                channels: channels as u8,
                len,
                samples: &ints,
            })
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
        match result {
            Ok(()) => fed += len as u64,
            Err(_) => assert_eq!(meter.loudness(), before),
        }
        let measured = meter.loudness();
        assert_eq!(measured.samples, fed);
        check(&measured);
    }
    check(&Meter::album([&meter, &meter]));
});
