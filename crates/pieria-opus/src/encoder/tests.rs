use super::*;
use crate::Decoder;

/// A test signal of `len` samples per channel, planar: tones, a chirp, noise and clicks, each
/// channel different, so every kind of frame turns up.
fn signal(channels: usize, len: usize, seed: u32) -> Vec<f32> {
    let mut out = Vec::with_capacity(channels * len);
    let mut rng = seed;
    for c in 0..channels {
        for i in 0..len {
            let t = i as f32 / 48_000.0;
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (rng >> 9) as f32 / (1 << 23) as f32 - 1.0;
            let tone = (2.0 * std::f32::consts::PI * (220.0 + 110.0 * c as f32) * t).sin();
            let chirp = (2.0 * std::f32::consts::PI * (200.0 + 4000.0 * t) * t).sin();
            let click = if i % 9_600 < 40 { 0.8 } else { 0.0 };
            let section = (i / 12_000) % 4;
            let v = match section {
                0 => 0.5 * tone + 0.2 * chirp,
                1 => 0.3 * noise,
                2 => 0.4 * chirp + click,
                _ => 0.25 * tone + 0.1 * noise * (1.0 + (t * 3.0).sin()),
            };
            out.push(v);
        }
    }
    out
}

/// Encodes `pcm` (planar) and gives the packets with each one's final range.
fn encode(settings: Settings, pcm: &[f32]) -> (Vec<(Vec<u8>, u32)>, Summary) {
    let channels = usize::from(settings.channels);
    let len = pcm.len() / channels;
    let mut enc = Encoder::new(settings, &Limits::default()).unwrap();
    let mut packets = Vec::new();
    // Blocks of an odd length, so frames straddle them.
    let mut at = 0;
    while at < len {
        let n = 777.min(len - at);
        let samples: Vec<f32> = (0..channels)
            .flat_map(|c| pcm[c * len + at..c * len + at + n].iter().copied())
            .collect();
        let block = FloatBlock {
            sample_rate: 48_000,
            channels: settings.channels,
            len: n,
            samples: &samples,
        };
        let mut got = Vec::new();
        enc.push(&block, |p| {
            got.push(p.to_vec());
            Ok(())
        })
        .unwrap();
        // Each packet's range is the encoder's after it; push makes at most one here.
        assert!(got.len() <= 1);
        packets.extend(got.into_iter().map(|p| (p, enc.final_range())));
        at += n;
    }
    let mut rest = Vec::new();
    let mut ranges = Vec::new();
    let mut last = enc.clone();
    let summary = {
        // Finish one packet at a time to read each one's range.
        let needed = (last.given + DELAY as u64).div_ceil(FRAME as u64);
        while last.packets < needed {
            let channels = usize::from(last.settings.channels);
            let held = last.held;
            last.pcm.get_mut(held * channels..).unwrap().fill(0.0);
            last.packet(&mut |p: &[u8]| {
                rest.push(p.to_vec());
                Ok(())
            })
            .unwrap();
            ranges.push(last.final_range());
        }
        let summary = enc.finish(|_| Ok(())).unwrap();
        assert_eq!(summary.packets, last.packets);
        summary
    };
    packets.extend(rest.into_iter().zip(ranges));
    (packets, summary)
}

/// Decodes `packets` with Pieria's decoder, checking each one ends on the encoder's range, and
/// gives the planar output with the delay dropped and the length trimmed to `len`.
fn decode(channels: u8, packets: &[(Vec<u8>, u32)], len: usize) -> Vec<Vec<f32>> {
    let mut dec = Decoder::new(channels).unwrap();
    let mut out = vec![Vec::new(); usize::from(channels)];
    for (i, (p, range)) in packets.iter().enumerate() {
        let block = dec.decode(p).unwrap();
        assert_eq!(block.len, FRAME);
        for (c, o) in out.iter_mut().enumerate() {
            o.extend_from_slice(&block.samples[c * block.len..(c + 1) * block.len]);
        }
        assert_eq!(dec.final_range(), *range, "packet {i} of {}", packets.len());
    }
    for o in &mut out {
        o.drain(..DELAY);
        assert!(o.len() >= len);
        o.truncate(len);
    }
    out
}

fn snr(reference: &[f32], got: &[f32]) -> f64 {
    let signal: f64 = reference.iter().map(|&v| f64::from(v).powi(2)).sum();
    let noise: f64 = reference
        .iter()
        .zip(got)
        .map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2))
        .sum();
    10.0 * (signal / noise.max(1e-30)).log10()
}

#[test]
fn every_packet_decodes_to_the_encoders_final_range() {
    for (channels, bitrate) in [
        (1, 64_000),
        (2, 96_000),
        (2, 160_000),
        (1, 6_000),
        (2, 510_000),
    ] {
        let len = 48_000 + 123;
        let pcm = signal(channels, len, 7);
        let settings = Settings {
            channels: channels as u8,
            bitrate,
        };
        let (packets, summary) = encode(settings, &pcm);
        assert_eq!(summary.samples, len as u64);
        assert_eq!(
            packets.len() as u64,
            (len as u64 + DELAY as u64).div_ceil(FRAME as u64)
        );
        let out = decode(channels as u8, &packets, len);
        if bitrate >= 64_000 {
            for c in 0..channels {
                let s = snr(&pcm[c * len..(c + 1) * len], &out[c]);
                assert!(
                    s > 10.0,
                    "{channels} ch at {bitrate}: channel {c} SNR {s:.1} dB"
                );
            }
        }
    }
}

#[test]
fn the_delay_is_the_overlap() {
    // A click at sample t comes out at t: the decoder's output, less DELAY samples, lines up.
    let len = 9_600;
    let mut pcm = vec![0f32; len];
    pcm[4_000] = 0.9;
    let settings = Settings {
        channels: 1,
        bitrate: 256_000,
    };
    let (packets, _) = encode(settings, &pcm);
    let out = decode(1, &packets, len);
    let peak = (0..len)
        .max_by(|&a, &b| out[0][a].abs().total_cmp(&out[0][b].abs()))
        .unwrap();
    assert_eq!(peak, 4_000);
}

#[test]
fn the_rate_follows_the_target() {
    let len = 48_000 * 3;
    for (channels, bitrate) in [(2usize, 96_000u32), (2, 160_000), (1, 64_000)] {
        let pcm = signal(channels, len, 3);
        let settings = Settings {
            channels: channels as u8,
            bitrate,
        };
        let (packets, _) = encode(settings, &pcm);
        let bytes: usize = packets.iter().map(|(p, _)| p.len()).sum();
        let rate = bytes as f64 * 8.0 / (packets.len() as f64 * 0.02);
        let ratio = rate / f64::from(bitrate);
        assert!(
            (0.85..1.15).contains(&ratio),
            "{channels} ch at {bitrate}: {rate:.0} bit/s"
        );
    }
}

#[test]
fn silence_codes_in_three_bytes() {
    let settings = Settings {
        channels: 2,
        bitrate: 160_000,
    };
    let (packets, _) = encode(settings, &vec![0.0; 2 * 4_800]);
    for (p, _) in &packets {
        assert_eq!(p.len(), 3);
    }
    let out = decode(2, &packets, 4_800);
    assert!(out.iter().flatten().all(|&v| v == 0.0));
}

#[test]
fn bad_settings_and_blocks_are_refused() {
    let limits = Limits::default();
    for (channels, bitrate) in [(0, 64_000), (3, 64_000), (2, 5_999), (2, 510_001)] {
        assert!(Encoder::new(Settings { channels, bitrate }, &limits).is_err());
    }
    let mut enc = Encoder::new(
        Settings {
            channels: 2,
            bitrate: 64_000,
        },
        &limits,
    )
    .unwrap();
    let samples = [0f32; 20];
    for (rate, channels, len) in [(44_100, 2, 10), (48_000, 1, 10), (48_000, 2, 11)] {
        let block = FloatBlock {
            sample_rate: rate,
            channels,
            len,
            samples: &samples,
        };
        assert!(enc.push(&block, |_| Ok(())).is_err());
    }
}
