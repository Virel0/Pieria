//! Reads any bytes as two inputs of raw frames, in a format, size and window the first bytes
//! choose, and scores one against the other with `pieria-quality` on one thread and on
//! several: nothing panics, both give the same scores or the same error, and every score is
//! within SSIM's range of −1 to 1. Then reads the same two inputs as raw audio, in a channel
//! count (1 to 256), rate (40 to 192 kHz) and delay (up to about 16,000 samples) the same bytes
//! choose, as they are (so with samples of any size, too large ones and ones that aren't
//! numbers among them) or with every sample brought within ±2, and scores them with the
//! noise-to-mask ratio the same two ways: nothing panics, both give the same numbers bit for
//! bit or the same error, and with any frame counted nothing is "not a number" and the share
//! of frames above 0 dB is a percentage.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::{Limits, Threads};
use pieria_quality::{Audio, Format, Layout, Noise, Window, compare, noise};

const FORMATS: [Format; 4] = [Format::Yuv420p, Format::Yuv420p10le, Format::Nv12, Format::P010];

const RATES: [u32; 8] = [40_000, 44_100, 48_000, 64_512, 88_200, 96_000, 176_400, 192_000];

/// The numbers' bits, so two results that aren't numbers compare equal.
fn bits(n: &Noise) -> Vec<u64> {
    let mut v = vec![n.snr.to_bits(), n.nmr.to_bits(), n.bad.to_bits(), n.frames as u64];
    v.extend(n.bands.iter().map(|b| b.map_or(1, f64::to_bits)));
    v
}

/// `bytes` with every 32-bit sample's top exponent bit cleared: within ±2, never too large.
fn tame(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for [_, _, _, top] in out.as_chunks_mut::<4>().0 {
        *top &= 0xbf;
    }
    out
}

/// Scores `a` against `b` as audio on one thread and on `threads`, and checks the numbers.
fn audio(a: &[u8], b: &[u8], audio: &Audio, limits: &Limits, threads: Threads) {
    let one = noise(a, b, audio, limits, Threads::ONE);
    let many = noise(a, b, audio, limits, threads);
    assert_eq!(one.as_ref().map(bits), many.as_ref().map(bits));
    let Ok(n) = one else {
        return;
    };
    assert!(!n.snr.is_nan(), "{n:?}");
    if n.frames == 0 {
        assert!(n.nmr.is_nan() && n.bad.is_nan(), "{n:?}");
        return;
    }
    assert!(!n.nmr.is_nan() && n.nmr < f64::INFINITY, "{n:?}");
    assert!((0.0..=100.0).contains(&n.bad), "{n:?}");
    assert!(n.bands.iter().flatten().all(|b| !b.is_nan()), "{n:?}");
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
    // Room for one worker of up to 50 channels, or several of fewer.
    let wide = Limits {
        max_allocation: 16 << 20,
        ..Limits::default()
    };
    let channels = u16::from(width) + 1;
    let rate = RATES[usize::from(height % 8)];
    let delay = u64::from(height >> 3) * 509;
    if let Ok(layout) = Audio::new(channels, rate, delay, &wide) {
        if choice & 0x80 == 0 {
            audio(&tame(a), &tame(b), &layout, &wide, threads);
        } else {
            audio(a, b, &layout, &wide, threads);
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
