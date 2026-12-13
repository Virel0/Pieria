//! Compresses any bytes as audio with `pieria-compress`, at settings the first bytes choose,
//! in blocks: nothing panics, and finite samples stay finite. Then limits them with its
//! true-peak limiter, samples that aren't numbers among them: as many samples come out as went
//! in, every one a number, and none past the ceiling.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_compress::limiter::Limiter;
use pieria_compress::{Compressor, Settings};

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c, d, e], rest)) = data.split_first_chunk::<5>() else {
        return;
    };
    let settings = Settings {
        threshold: (f64::from(a) + 1.0) / 256.0,
        ratio: 1.0 + f64::from(b % 20),
        attack_ms: 0.01 + f64::from(c) * 4.0,
        release_ms: 0.01 + f64::from(d) * 30.0,
        makeup: 1.0 + f64::from(e % 64),
        knee: 1.0 + f64::from(e / 64) * 2.0,
    };
    let channels = 1 + usize::from(a % 8);
    let Ok(mut compressor) = Compressor::new(settings, 8000 + u32::from(b) * 700) else {
        return;
    };
    let samples: Vec<f32> = rest
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&w| f32::from_le_bytes(w))
        .collect();
    let finite = samples.iter().all(|x| x.abs() < 1e30);
    for block in samples.chunks(channels * 37) {
        let len = block.len() / channels;
        let mut planar = block[..len * channels].to_vec();
        compressor.process(&mut planar, channels, len);
        if finite {
            assert!(planar.iter().all(|x| x.is_finite()));
        }
    }
    // The limiter takes what isn't a number as silence, so it gets every sample as it is.
    let ceiling = (f32::from(c) + 1.0) / 256.0;
    let mut limiter = Limiter::new(8000 + u32::from(b) * 700, channels as u8, ceiling);
    let (mut out, mut total) = (Vec::new(), 0);
    for block in samples.chunks(channels * 53) {
        let len = block.len() / channels;
        limiter.push(&block[..len * channels], len, &mut out);
        total += len;
    }
    limiter.finish(&mut out);
    assert_eq!(out.len(), total * channels);
    assert!(out.iter().all(|x| x.is_finite() && x.abs() <= ceiling * 1.001), "{ceiling}");
});
