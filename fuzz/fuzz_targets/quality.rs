//! Reads any bytes as two inputs of raw frames, in a format, size and window the first bytes
//! choose, and scores one against the other with `pieria-quality` on one thread and on
//! several: nothing panics, both give the same scores or the same error, and every score is
//! within SSIM's range of −1 to 1. Then reads the same two inputs as raw audio, in a channel
//! count, rate and delay the same bytes choose, and scores them with the noise-to-mask ratio
//! the same two ways: nothing panics, both give the same numbers bit for bit or the same error,
//! and the share of frames above 0 dB is a percentage.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::{Limits, Threads};
use pieria_quality::{Audio, Format, Layout, Noise, Window, compare, noise};

const FORMATS: [Format; 4] = [Format::Yuv420p, Format::Yuv420p10le, Format::Nv12, Format::P010];

const RATES: [u32; 4] = [40_000, 44_100, 48_000, 96_000];

/// The numbers' bits, so two results that aren't numbers compare equal.
fn bits(n: &Noise) -> Vec<u64> {
    let mut v = vec![n.snr.to_bits(), n.nmr.to_bits(), n.bad.to_bits(), n.frames as u64];
    v.extend(n.bands.iter().map(|b| b.to_bits()));
    v
}

fuzz_target!(|data: &[u8]| {
    let Some((&[choice, width, height], rest)) = data.split_first_chunk::<3>() else {
        return;
    };
    let format = FORMATS[usize::from(choice % 4)];
    let window = if choice & 4 == 0 {
        Window::Gaussian
    } else {
        Window::Blocks
    };
    let limits = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    let (w, h) = (u32::from(width % 48) + 1, u32::from(height % 48) + 1);
    let Ok(layout) = Layout::new(format, w, h, &limits) else {
        return;
    };
    // Mostly inputs of the same length; now and then of lengths one byte apart.
    let half = rest.len() / 2;
    let (a, b) = if choice & 8 == 0 {
        (&rest[..half], &rest[half..2 * half])
    } else {
        rest.split_at(half)
    };
    let threads = Threads::new(2 + usize::from(choice >> 4) % 3);
    let channels = u16::from(width % 4) + 1;
    let rate = RATES[usize::from(height % 4)];
    if let Ok(audio) = Audio::new(channels, rate, u64::from(height >> 2), &limits) {
        let one = noise(a, b, &audio, &limits, Threads::ONE);
        let many = noise(a, b, &audio, &limits, threads);
        assert_eq!(one.as_ref().map(bits), many.as_ref().map(bits));
        if let Ok(n) = one {
            assert!(n.bad.is_nan() || (0.0..=100.0).contains(&n.bad), "{n:?}");
        }
    }
    let one = compare(a, b, &layout, window, &limits, Threads::ONE);
    assert_eq!(compare(a, b, &layout, window, &limits, threads), one);
    if let Ok(summary) = one {
        for s in summary.frames.iter().chain([&summary.mean]) {
            for score in [s.y, s.u, s.v, s.all] {
                assert!((-1.0 - 1e-9..=1.0 + 1e-9).contains(&score), "{score}");
            }
        }
    }
});
