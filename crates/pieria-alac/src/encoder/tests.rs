use crate::decoder::Decoder;

use pieria_core::Threads;

use super::*;

/// A source of numbers for test signals.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> i32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as i32
    }
}

/// Planar test audio of `kind` for `channels` channels of `len` samples at `depth` bits.
fn signal(kind: u32, channels: usize, len: usize, depth: u32) -> Vec<i32> {
    let top = 1i64 << (depth - 1);
    let mut noise = Noise(kind * 7919 + 1);
    let mut out = Vec::with_capacity(channels * len);
    for c in 0..channels {
        for i in 0..len {
            let t = i as f64;
            let v: i64 = match kind {
                0 => 0,
                1 => ((t * (0.01 + 0.003 * c as f64)).sin() * 0.8 * top as f64) as i64,
                2 => i64::from(noise.next()) >> (32 - depth),
                3 if i % 2 == 0 => top - 1,
                3 => -top,
                4 => {
                    (((t * 0.02).sin() * 0.5 * top as f64) as i64)
                        + (i64::from(noise.next()) >> (40 - depth.min(39)))
                }
                _ => (i as i64 * 977 + c as i64 * 31) % (2 * top) - top,
            };
            out.push(v.clamp(-top, top - 1) as i32);
        }
    }
    out
}

/// Encodes `samples` in blocks of `piece`, decodes every frame and checks it is the input.
fn round_trip(settings: Settings, samples: &[i32], piece: usize) -> u64 {
    let channels = usize::from(settings.channels);
    let len = samples.len() / channels;
    let mut encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let mut frames: Vec<(Vec<u8>, u64, u32)> = Vec::new();
    let mut keep = |f: Frame<'_>| {
        frames.push((f.data.to_vec(), f.first_sample, f.samples));
        Ok(())
    };
    let mut done = 0;
    let mut block = Vec::new();
    while done < len {
        let take = piece.min(len - done);
        block.clear();
        for c in 0..channels {
            block.extend_from_slice(&samples[c * len + done..c * len + done + take]);
        }
        let b = Block {
            sample_rate: settings.sample_rate,
            bits_per_sample: settings.bit_depth,
            channels: settings.channels,
            len: take,
            samples: &block,
        };
        encoder.push(&b, &mut keep).unwrap();
        done += take;
    }
    let config = encoder.finish(&mut keep).unwrap();
    let config = Config::parse(&config.cookie()).unwrap();
    let mut decoder = Decoder::new(config, Limits::default());
    let mut at = 0u64;
    let mut bytes = 0;
    for (data, first, n) in &frames {
        assert_eq!(*first, at);
        bytes += data.len() as u64;
        assert!(data.len() as u32 <= config.max_frame_bytes);
        let block = decoder.decode(data).unwrap();
        assert_eq!(block.len, *n as usize);
        for c in 0..channels {
            let from = at as usize;
            assert_eq!(
                block.channel(c).unwrap(),
                &samples[c * len + from..c * len + from + *n as usize],
                "channel {c} of the frame at {at}"
            );
        }
        at += u64::from(*n);
    }
    assert_eq!(at, len as u64);
    bytes
}

#[test]
fn every_shape_decodes_to_its_input() {
    for depth in [16u8, 20, 24, 32] {
        for channels in 1..=8u8 {
            for kind in 0..6 {
                let settings = Settings::new(44_100, channels, depth);
                let len = 4096 + 1000;
                let samples = signal(kind, usize::from(channels), len, u32::from(depth));
                round_trip(settings, &samples, 1500);
            }
        }
    }
}

#[test]
fn short_frames_and_short_streams() {
    for frame_length in [1, 2, 9, 352, 4095] {
        for len in [0, 1, 2, 3, 10, 353, 5000] {
            let settings = Settings {
                frame_length,
                ..Settings::new(8000, 2, 16)
            };
            round_trip(settings, &signal(4, 2, len, 16), 777);
        }
    }
}

#[test]
fn noise_is_escaped_and_tones_compressed() {
    let settings = Settings::new(48_000, 2, 16);
    let noise = round_trip(settings, &signal(2, 2, 4096, 16), 4096);
    // Two 16-bit channels whole, each element's 23-bit header, the end tag, padding.
    assert_eq!(noise, (2 * 16 * 4096 + 23 + 3) / 8 + 1);
    let tone = round_trip(settings, &signal(1, 2, 4096, 16), 4096);
    assert!(tone < noise / 4, "{tone}");
}

#[test]
fn refuses_what_it_cant_encode() {
    let limits = Limits::default();
    for (rate, channels, depth, frame) in [
        (44_100, 2, 8, 4096),
        (44_100, 9, 16, 4096),
        (44_100, 0, 16, 4096),
        (0, 2, 16, 4096),
        (44_100, 2, 16, 4097),
        (44_100, 2, 16, 0),
    ] {
        let settings = Settings {
            frame_length: frame,
            ..Settings::new(rate, channels, depth)
        };
        assert!(Encoder::new(settings, &limits).is_err());
    }
    let mut encoder = Encoder::new(Settings::new(44_100, 1, 16), &limits).unwrap();
    let block = |bits, samples: &'static [i32]| Block {
        sample_rate: 44_100,
        bits_per_sample: bits,
        channels: 1,
        len: samples.len(),
        samples,
    };
    let ignore = |_: Frame<'_>| Ok(());
    assert!(encoder.push(&block(24, &[0]), ignore).is_err());
    assert!(encoder.push(&block(16, &[32_768]), ignore).is_err());
    assert!(encoder.push(&block(16, &[-32_768, 32_767]), ignore).is_ok());
}

#[test]
fn threads_give_the_same_frames() {
    let encode = |threads: usize, len: usize, piece: usize| {
        let settings = Settings::new(44_100, 3, 24);
        let samples = signal(4, 3, len, 24);
        let mut encoder =
            Encoder::with_threads(settings, Threads::new(threads), &Limits::default()).unwrap();
        let mut out = Vec::new();
        let mut keep = |f: Frame<'_>| {
            out.push((f.data.to_vec(), f.first_sample, f.samples));
            Ok(())
        };
        let mut done = 0;
        let mut block = Vec::new();
        while done < len {
            let take = piece.min(len - done);
            block.clear();
            for c in 0..3 {
                block.extend_from_slice(&samples[c * len + done..c * len + done + take]);
            }
            let b = Block {
                sample_rate: 44_100,
                bits_per_sample: 24,
                channels: 3,
                len: take,
                samples: &block,
            };
            encoder.push(&b, &mut keep).unwrap();
            done += take;
        }
        let config = encoder.finish(&mut keep).unwrap();
        (out, config)
    };
    for len in [0, 1, 4096, 4097, 3 * 4096 * 8 + 5, 70 * 4096] {
        let one = encode(1, len, 3000);
        for threads in [2, 3, 4, 7] {
            assert_eq!(
                encode(threads, len, 10_000),
                one,
                "{threads} threads, {len} samples"
            );
        }
    }
}

#[test]
fn eight_threads_of_stereo_ask_for_under_4_mib() {
    // The batch and the workers' room grow with the threads; on 8 they stay small enough that
    // a conversion's peak memory stays under ffmpeg's.
    let limits = Limits {
        max_allocation: 4 << 20,
        ..Limits::default()
    };
    let settings = Settings::new(44_100, 2, 16);
    assert!(Encoder::with_threads(settings, Threads::new(8), &limits).is_ok());
}
