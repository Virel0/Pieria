//! Looks for silence in any bytes as audio with `pieria-silence`, at a level, duration and bit
//! depth the first bytes choose, in blocks: nothing panics, and the silences found are in order,
//! each at least the duration long and within the samples given.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::audio::{Block, FloatBlock};
use pieria_silence::Detector;

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c], rest)) = data.split_first_chunk::<3>() else {
        return;
    };
    let noise = (f64::from(a) + 1.0) / 256.0;
    let rate = 8000;
    let seconds = f64::from(b) / 1000.0;
    let Ok(mut detector) = Detector::new(noise, seconds, rate) else {
        return;
    };
    let channels = 1 + usize::from(c % 4);
    let bits = [8u8, 16, 24, 32][usize::from(c / 4 % 4)];
    let float = c >= 128;
    let words: Vec<i32> = rest
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&w| i32::from_le_bytes(w))
        .collect();
    let mut total = 0u64;
    for piece in words.chunks(channels * 29) {
        let len = piece.len() / channels;
        let piece = &piece[..len * channels];
        if float {
            let samples: Vec<f32> = piece.iter().map(|&w| f32::from_bits(w as u32)).collect();
            detector.floats(&FloatBlock {
                sample_rate: rate,
                channels: channels as u8,
                len,
                samples: &samples,
            });
        } else {
            let unused = 32 - u32::from(bits);
            let samples: Vec<i32> = piece.iter().map(|&w| (w << unused) >> unused).collect();
            detector.integers(&Block {
                sample_rate: rate,
                bits_per_sample: bits,
                channels: channels as u8,
                len,
                samples: &samples,
            });
        }
        total += len as u64;
    }
    let shortest = (seconds * f64::from(rate)).floor() as u64;
    let mut after = 0;
    for s in detector.finish() {
        assert!(s.start >= after && s.end <= total && s.end - s.start >= shortest);
        after = s.end;
    }
});
