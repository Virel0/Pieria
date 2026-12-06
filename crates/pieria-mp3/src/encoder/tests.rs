use super::*;
use crate::{Decoder, Header};

/// A test signal: a tone and noise, quiet for its first third, then a click.
fn signal(len: usize, rate: u32, channels: usize) -> Vec<f32> {
    let mut x = 0x1234_5678u32;
    let mut out = vec![0.0f32; len * channels];
    for c in 0..channels {
        for n in 0..len {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let noise = (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
            let t = n as f32 / rate as f32;
            let tone = (std::f32::consts::TAU * (440.0 + 110.0 * c as f32) * t).sin();
            let level = if n < len / 3 { 0.001 } else { 1.0 };
            let click = if n == 2 * len / 3 { 0.9 } else { 0.0 };
            out[c * len + n] = level * (0.3 * tone + 0.1 * noise) + click;
        }
    }
    out
}

/// Encodes planar `x` in blocks of `chunk` samples on `threads` threads.
fn encode(settings: Settings, x: &[f32], chunk: usize, threads: usize) -> Vec<Vec<u8>> {
    let channels = usize::from(settings.channels);
    let len = x.len() / channels;
    let mut encoder =
        Encoder::with_threads(settings, &Limits::default(), Threads::new(threads)).unwrap();
    let mut frames: Vec<Vec<u8>> = Vec::new();
    let mut at = 0;
    while at < len {
        let take = chunk.min(len - at);
        let block: Vec<f32> = (0..channels)
            .flat_map(|c| x[c * len + at..c * len + at + take].iter().copied())
            .collect();
        let block = FloatBlock {
            sample_rate: settings.sample_rate,
            channels: settings.channels,
            len: take,
            samples: &block,
        };
        encoder
            .push(&block, |f| {
                frames.push(f.to_vec());
                Ok(())
            })
            .unwrap();
        at += take;
    }
    let summary = encoder
        .finish(|f| {
            frames.push(f.to_vec());
            Ok(())
        })
        .unwrap();
    assert_eq!(summary.frames as usize, frames.len());
    assert_eq!(summary.samples as usize, len);
    frames
}

/// Decodes frames with the crate's decoder, planar.
fn decode(frames: &[Vec<u8>], channels: usize) -> Vec<Vec<f32>> {
    let mut decoder = Decoder::new();
    let mut out = vec![Vec::new(); channels];
    for f in frames {
        let (b, used) = decoder.decode(f).unwrap();
        assert_eq!(used, f.len());
        assert_eq!(usize::from(b.channels), channels);
        for (c, o) in out.iter_mut().enumerate() {
            o.extend_from_slice(&b.samples[c * b.len..(c + 1) * b.len]);
        }
    }
    out
}

/// The SNR of the decoded stream against the input, over the samples after the first third.
fn snr(x: &[f32], y: &[Vec<f32>]) -> f64 {
    let channels = y.len();
    let len = x.len() / channels;
    let (mut s, mut n) = (0.0f64, 0.0f64);
    for (c, y) in y.iter().enumerate() {
        for i in len / 3..len {
            let (a, b) = (f64::from(x[c * len + i]), f64::from(y[i + DELAY]));
            s += a * a;
            n += (a - b) * (a - b);
        }
    }
    10.0 * (s / n.max(1e-30)).log10()
}

#[test]
fn every_rate_and_channel_mode_decodes_to_the_input() {
    for rate in [
        44_100, 48_000, 32_000, 22_050, 24_000, 16_000, 11_025, 12_000, 8000,
    ] {
        for (channels, stereo) in [
            (1, Stereo::Joint),
            (2, Stereo::Joint),
            (2, Stereo::LeftRight),
        ] {
            let mut settings = Settings::new(rate, channels);
            settings.stereo = stereo;
            // 64, 32 and 16 kbit/s a channel at MPEG-1's, 2's and 2.5's rates: enough for
            // 12 dB, where the defaults (8 kbit/s for mono at MPEG-2.5's) aren't.
            let per_channel = [64, 32, 16][settings.version()];
            settings.rate = Rate::Constant(per_channel * 1000 * u32::from(channels));
            let len = rate as usize / 4;
            let x = signal(len, rate, usize::from(channels));
            let frames = encode(settings, &x, 4096, 1);
            let step = settings.frame_samples();
            assert_eq!(frames.len(), (len + DELAY).div_ceil(step));
            let y = decode(&frames, usize::from(channels));
            assert_eq!(y[0].len(), frames.len() * step);
            let snr = snr(&x, &y);
            assert!(snr > 12.0, "{rate} {channels} {stereo:?}: {snr}");
            for f in &frames {
                let h = Header::parse(f).unwrap();
                assert_eq!(h.sample_rate(), rate);
                assert_eq!(h.channels(), usize::from(channels));
                assert_eq!(h.mode == 1, stereo == Stereo::Joint && channels == 2);
            }
        }
    }
}

#[test]
fn constant_bit_rates_keep_their_bytes() {
    let x = signal(44_100, 44_100, 2);
    for kbps in [32, 128, 320] {
        let mut settings = Settings::new(44_100, 2);
        settings.rate = Rate::Constant(kbps * 1000);
        let frames = encode(settings, &x, 4096, 1);
        let bytes: usize = frames.iter().map(Vec::len).sum();
        // Frames of 144 bit rate / sample rate bytes, padded to keep the bit rate.
        let exact = frames.len() as u64 * 144 * u64::from(kbps) * 1000 / 44_100;
        assert_eq!(bytes as u64, exact, "{kbps}");
        for f in &frames {
            assert_eq!(Header::parse(f).unwrap().bitrate(), kbps * 1000);
        }
    }
}

#[test]
fn higher_bit_rates_and_qualities_sound_closer() {
    let x = signal(44_100, 44_100, 2);
    let mut last = 0.0;
    for kbps in [64, 128, 256] {
        let mut settings = Settings::new(44_100, 2);
        settings.rate = Rate::Constant(kbps * 1000);
        let snr = snr(&x, &decode(&encode(settings, &x, 4096, 1), 2));
        assert!(snr > last, "{kbps}: {snr} after {last}");
        last = snr;
    }
    let mut bytes = Vec::new();
    for quality in [0, 4, 9] {
        let mut settings = Settings::new(44_100, 2);
        settings.rate = Rate::Quality(quality);
        let frames = encode(settings, &x, 4096, 1);
        assert!(snr(&x, &decode(&frames, 2)) > 10.0);
        bytes.push(frames.iter().map(Vec::len).sum::<usize>());
    }
    assert!(bytes[0] > bytes[1] && bytes[1] > bytes[2], "{bytes:?}");
}

#[test]
fn blocks_of_any_length_and_any_threads_make_the_same_bytes() {
    let x = signal(30_000, 48_000, 2);
    let settings = Settings::new(48_000, 2);
    let whole = encode(settings, &x, 30_000, 1);
    assert_eq!(encode(settings, &x, 1, 1), whole);
    assert_eq!(encode(settings, &x, 777, 3), whole);
    assert_eq!(encode(settings, &x, 4096, 8), whole);
}

#[test]
fn the_delay_is_what_the_decoder_shows() {
    // A click alone comes out DELAY samples later, at its peak.
    let mut x = vec![0.0f32; 20_000];
    x[5000] = 0.8;
    let y = decode(&encode(Settings::new(44_100, 1), &x, 4096, 1), 1);
    let peak = (0..y[0].len())
        .max_by(|&a, &b| y[0][a].abs().total_cmp(&y[0][b].abs()))
        .unwrap();
    assert_eq!(peak, 5000 + DELAY);
}

#[test]
fn silence_overloads_and_nonsense_decode() {
    let len = 20_000;
    let mut x = vec![0.0f32; 2 * len];
    for (i, v) in x.iter_mut().enumerate().skip(len / 2) {
        *v = match i % 7 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => -1e9,
            _ => {
                if (i / 40) % 2 == 0 {
                    1.0
                } else {
                    -1.0
                }
            }
        };
    }
    for rate in [
        Rate::Constant(32_000),
        Rate::Constant(320_000),
        Rate::Quality(0),
    ] {
        let mut settings = Settings::new(44_100, 2);
        settings.rate = rate;
        let y = decode(&encode(settings, &x, 4096, 2), 2);
        assert!(y.iter().flatten().all(|s| s.is_finite()));
    }
    // Silence alone: the smallest frames a quality allows.
    let mut settings = Settings::new(44_100, 2);
    settings.rate = Rate::Quality(4);
    let frames = encode(settings, &vec![0.0; 2 * len], 4096, 1);
    assert!(
        frames
            .iter()
            .all(|f| Header::parse(f).unwrap().bitrate_index == 1)
    );
}

#[test]
fn settings_the_syntax_cant_carry_are_refused() {
    let limits = Limits::default();
    let mut s = Settings::new(44_100, 2);
    s.rate = Rate::Constant(144_000);
    assert!(Encoder::new(s, &limits).is_err());
    s.rate = Rate::Quality(10);
    assert!(Encoder::new(s, &limits).is_err());
    assert!(Encoder::new(Settings::new(44_000, 2), &limits).is_err());
    assert!(Encoder::new(Settings::new(44_100, 3), &limits).is_err());
    let mut lsf = Settings::new(22_050, 1);
    lsf.rate = Rate::Constant(144_000);
    assert!(Encoder::new(lsf, &limits).is_ok());
    let tiny = Limits {
        max_allocation: 1000,
        ..Limits::default()
    };
    assert!(Encoder::new(Settings::new(44_100, 2), &tiny).is_err());
    let mut encoder = Encoder::new(Settings::new(44_100, 2), &limits).unwrap();
    let mono = FloatBlock {
        sample_rate: 44_100,
        channels: 1,
        len: 10,
        samples: &[0.0; 10],
    };
    assert!(encoder.push(&mono, |_| Ok(())).is_err());
}
