//! Encodes any bytes as float PCM with `pieria-mp3`'s encoder, at settings the first bytes choose
//! (sample rate, channels, joint or left/right stereo, a constant bit rate the rate takes or a
//! quality, how the input is cut into blocks, how many threads), and decodes every frame with
//! the crate's decoder: nothing panics, every frame decodes to the settings' rate and channels,
//! a constant bit rate's frames have its bytes, there are as many frames as the samples and the
//! delay need, the samples come out finite, several threads make the same frames as one, and the
//! Info frame for the stream reads back as trimming it to the samples given.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::audio::FloatBlock;
use pieria_core::{Limits, Threads};
use pieria_mp3::encoder::info::{self, Stream};
use pieria_mp3::encoder::{DELAY, Rate, Settings, Stereo};
use pieria_mp3::{Decoder, Encoder, Header, Info};

const RATES: [u32; 9] = [44_100, 48_000, 32_000, 22_050, 24_000, 16_000, 11_025, 12_000, 8000];

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c, d], pcm)) = data.split_first_chunk::<4>() else {
        return;
    };
    let rate = RATES[usize::from(a % 9)];
    let channels = 1 + (a / 9) % 2;
    let mut settings = Settings::new(rate, channels);
    if a & 0x80 != 0 {
        settings.stereo = Stereo::LeftRight;
    }
    let rates: Vec<u32> = settings.bit_rates().collect();
    settings.rate = if b & 0x80 == 0 {
        Rate::Constant(rates[usize::from(b) % rates.len()])
    } else {
        Rate::Quality(b % 10)
    };
    let chunk = 1 + usize::from(c) * 37;
    let channels = usize::from(channels);
    // Each sample from two bytes, now and then far past full scale or not a number.
    let samples: Vec<f32> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&s| match i16::from_le_bytes(s) {
            i16::MIN => f32::NAN,
            i16::MAX => 1e9,
            v => f32::from(v) / 32768.0,
        })
        .collect();
    let len = samples.len() / channels;
    let encode = |threads: Threads| {
        let mut encoder = Encoder::with_threads(settings, &Limits::default(), threads).unwrap();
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
    let step = settings.frame_samples();
    assert_eq!(frames.len(), (len + DELAY).div_ceil(step));
    let mut decoder = Decoder::new();
    for frame in &frames {
        let header = Header::parse(frame).unwrap();
        assert_eq!(header.sample_rate(), rate);
        assert_eq!(header.channels(), channels);
        if let Rate::Constant(bits) = settings.rate {
            assert_eq!(header.bitrate(), bits);
        }
        let (decoded, used) = decoder.decode(frame).unwrap();
        assert_eq!(used, frame.len());
        assert_eq!(decoded.len, step);
        assert!(decoded.samples.iter().all(|s| s.is_finite()));
    }
    let stream = Stream {
        frames: frames.iter().map(|f| f.len() as u32).collect(),
        samples: len as u64,
    };
    let frame = info::frame(&settings, &stream);
    assert_eq!(frame.len(), info::length(&settings));
    assert_eq!(Header::parse(&frame).unwrap().frame_length(), frame.len());
    let read = Info::parse(&frame).unwrap();
    assert_eq!(read.frames, Some(frames.len() as u32));
    assert_eq!(read.trim(frames.len() as u64, step as u64), Some((DELAY as u64, len as u64)));
});
