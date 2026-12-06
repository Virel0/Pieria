//! Encodes any bytes as float PCM with `pieria-ac3`'s encoder, AC-3 or E-AC-3 at settings the
//! first bytes choose (layout, sample rate, bit rate from the lowest to the highest, dialogue
//! level, how the input is cut into blocks, how many threads, and how the channels relate, so
//! that coupling, its phase flags and signs are reached as often as independent channels), and
//! decodes every frame with its decoder: nothing panics, every frame has the size its bit rate
//! gives and decodes, CRCs and all, to the layout encoded, there are as many frames as the
//! samples and the priming need, and several threads make the same frames as one.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_ac3::{
    AC3_BIT_RATES, Decoder, Encoder, FRAME_SAMPLES, Kind, Layout, MIN_BIT_RATE, Options,
    PRIMING, Settings,
};
use pieria_core::{Limits, Threads};
use pieria_core::audio::FloatBlock;

const RATES: [u32; 3] = [32_000, 44_100, 48_000];

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c, d, e, f], pcm)) = data.split_first_chunk::<6>() else {
        return;
    };
    let kind = if a & 1 == 0 { Kind::Ac3 } else { Kind::Eac3 };
    let layout = Layout {
        acmod: 1 + (a >> 1) % 7,
        lfe: a & 0x80 != 0,
    };
    let rate = RATES[usize::from(b % 3)];
    let mut settings = Settings::new(kind, rate, layout);
    settings.bit_rate = match kind {
        Kind::Ac3 => AC3_BIT_RATES[usize::from(c) % AC3_BIT_RATES.len()] * 1000,
        // From the lowest to what 2048 words a frame hold at this rate, in 256 steps.
        Kind::Eac3 => {
            let top = 2048 * 16 * u64::from(rate) / 1536;
            let step = (top - u64::from(MIN_BIT_RATE)) / 255;
            MIN_BIT_RATE + (step * u64::from(c)) as u32
        }
    };
    settings.dialnorm = 1 + d % 31;
    let chunk = 1 + usize::from(e) * 23;
    let channels = layout.channels();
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
    let samples = relate(samples, channels, f);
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
        let count = encoder.finish(&mut keep).unwrap();
        assert_eq!(count as usize, frames.len());
        frames
    };
    let frames = encode(Threads::ONE);
    let threads = 2 + usize::from(d / 31) % 3;
    assert_eq!(encode(Threads::new(threads)), frames);
    assert_eq!(frames.len(), (len + PRIMING).div_ceil(FRAME_SAMPLES));
    let mut decoder = Decoder::new(Options::default());
    let bits = |n: u64| n * 1536 * u64::from(settings.bit_rate) / u64::from(rate) / 16;
    for (i, frame) in frames.iter().enumerate() {
        let i = i as u64;
        assert_eq!(frame.len() as u64, 2 * (bits(i + 1) - bits(i)));
        let (decoded, used) = decoder.decode(frame).unwrap();
        assert_eq!(used, frame.len());
        assert_eq!(decoded.layout, layout);
        assert_eq!(decoded.dialnorm, settings.dialnorm);
        assert_eq!(decoded.audio.len, FRAME_SAMPLES);
        for c in 0..channels {
            assert!(decoded.audio.channel(c).unwrap().iter().all(|s| s.is_finite()));
        }
    }
});

/// Turns interleaved `samples` into channels that share what coupling looks for, as `mode`
/// says: left as they are; each the first channel at a gain of its own, some turned over; half
/// the first channel's and half their own; or the first channel's with the second silent.
fn relate(mut samples: Vec<f32>, channels: usize, mode: u8) -> Vec<f32> {
    const GAINS: [f32; 6] = [1.0, -0.7, 0.5, -0.3, 0.9, 1.0];
    if mode % 4 == 0 {
        return samples;
    }
    for frame in samples.chunks_exact_mut(channels) {
        let first = frame[0];
        for (ch, (s, g)) in frame.iter_mut().zip(GAINS).enumerate().skip(1) {
            *s = match mode % 4 {
                1 => g * first,
                2 => 0.5 * (g * first + *s),
                _ if ch == 1 => 0.0,
                _ => g * first,
            };
        }
    }
    samples
}
