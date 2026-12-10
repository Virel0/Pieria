//! Encodes any bytes as float PCM with `pieria-aac`'s encoder, at settings the first bytes choose
//! (sample rate, channels, a constant or average bit rate or a quality, how the input is cut
//! into blocks, how many threads, raw frames or ADTS, and whether the samples come in decaying
//! bursts, which temporal noise shaping takes up), and decodes every frame with the crate's
//! decoder: nothing panics, there are as many frames as the samples and the delay need, every
//! frame fits the decoder's buffer and decodes to the settings' channels, the samples come out
//! finite, several threads make the same frames as one, and a constant bit rate's frames add up
//! to no more than it.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_aac::Decoder;
use pieria_aac::encoder::{DELAY, Encoder, Rate, Settings};
use pieria_core::audio::FloatBlock;
use pieria_core::{Limits, Threads};
use pieria_headers::aac::parse_adts;

const RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];
const CHANNELS: [u8; 5] = [1, 2, 3, 5, 6];

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c, d], pcm)) = data.split_first_chunk::<4>() else {
        return;
    };
    let rate = RATES[usize::from(a % 13)];
    let channels = CHANNELS[usize::from(a / 13 % 5)];
    let adts = a >= 13 * 5 * 2;
    let mut settings = Settings::new(rate, channels);
    let least = 8000 * u32::from(channels);
    let span = settings.most_bit_rate() - least;
    let bits = least + (u32::from(b) * span) / 255;
    settings.rate = match d % 3 {
        0 => Rate::Constant(bits),
        1 => Rate::Average(bits),
        _ => Rate::Quality(b % 10),
    };
    let chunk = 1 + usize::from(c) * 37;
    let channels = usize::from(channels);
    let bursts = d / 3 % 2 == 1;
    // Each sample from two bytes, now and then far past full scale or not a number; in bursts,
    // under an envelope that falls to a tenth every 180 samples and rises again every 600.
    let samples: Vec<f32> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let envelope = if bursts {
                (-((i / channels % 600) as f32) / 80.0).exp()
            } else {
                1.0
            };
            match i16::from_le_bytes(s) {
                i16::MIN => f32::NAN,
                i16::MAX => 1e9,
                v => envelope * f32::from(v) / 32768.0,
            }
        })
        .collect();
    let len = samples.len() / channels;
    let encode = |threads: Threads| {
        let mut encoder = Encoder::with_threads(settings, &Limits::default(), threads).unwrap();
        if adts {
            encoder = encoder.adts();
        }
        let mut frames: Vec<Vec<u8>> = Vec::new();
        let mut keep = |f: &[u8]| {
            frames.push(f.to_vec());
            Ok(())
        };
        let mut at = 0;
        while at < len {
            let take = chunk.min(len - at);
            // Planar, as the encoder takes it.
            let block: Vec<f32> = (0..channels)
                .flat_map(|ch| {
                    samples.iter().skip(ch).step_by(channels).skip(at).take(take).copied()
                })
                .collect();
            let block = FloatBlock {
                sample_rate: rate,
                channels: channels as u8,
                len: take,
                samples: &block,
            };
            encoder.push(&block, &mut keep).unwrap();
            at += take;
        }
        let summary = encoder.finish(&mut keep).unwrap();
        assert_eq!(summary.frames as usize, frames.len());
        frames
    };
    let frames = encode(Threads::ONE);
    assert_eq!(encode(Threads::new(2 + usize::from(d % 3))), frames);
    assert_eq!(frames.len(), (len + DELAY).div_ceil(1024));
    let mut decoder = Decoder::from_audio_specific_config(&settings.audio_specific_config()).unwrap();
    let mut bits = 0u64;
    for frame in &frames {
        let raw = if adts {
            let header = parse_adts(frame).unwrap();
            assert_eq!(header.frame_length, frame.len());
            &frame[7..]
        } else {
            &frame[..]
        };
        bits += 8 * raw.len() as u64;
        assert!(8 * raw.len() <= 6144 * channels);
        let decoded = decoder.decode(raw).unwrap();
        assert_eq!(usize::from(decoded.channels), channels);
        assert_eq!(decoded.len, 1024);
        assert!(decoded.samples.iter().all(|s| s.is_finite()));
    }
    if let Rate::Constant(rate_bits) | Rate::Average(rate_bits) = settings.rate {
        let n = frames.len() as u64;
        assert!(bits <= n * 1024 * u64::from(rate_bits) / u64::from(rate) + 7);
    }
});
