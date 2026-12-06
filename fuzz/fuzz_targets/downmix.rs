//! Folds any bytes down as audio with `pieria-downmix`, its speakers, layout, levels and bit
//! depth chosen by the first bytes: nothing panics, every output is as long as the input,
//! integers stay within their bit depth, and finite floats stay finite.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::audio::{Block, FloatBlock};
use pieria_downmix::{Downmix, Layout, Levels};

const LAYOUTS: [Layout; 5] = [
    Layout::Mono,
    Layout::Stereo,
    Layout::Surround51,
    Layout::Side51,
    Layout::Side50,
];

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c, d], rest)) = data.split_first_chunk::<4>() else {
        return;
    };
    let channels = 1 + usize::from(a % 8);
    // A speaker bit, or 0, for each channel, from the bytes after the header.
    let Some((picks, samples)) = rest.split_at_checked(channels) else {
        return;
    };
    let speakers: Vec<u32> = picks
        .iter()
        .map(|&p| if p % 24 == 23 { 0 } else { 1 << (p % 24) })
        .collect();
    let levels = Levels {
        centre: f64::from(b) / 255.0,
        surround: f64::from(c) / 255.0,
        lfe: f64::from(d % 128) / 127.0,
    };
    let to = LAYOUTS[usize::from(a / 8 % 5)];
    let Ok(mix) = Downmix::new(&speakers, to, levels, d >= 128) else {
        return;
    };
    let words: Vec<i32> = samples
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&w| i32::from_le_bytes(w))
        .collect();
    let len = words.len() / channels;
    let words = &words[..len * channels];
    let bits = [8u8, 12, 16, 20, 24, 32][usize::from(a / 24 % 6)];
    let unused = 32 - u32::from(bits);
    let ints: Vec<i32> = words.iter().map(|&w| (w << unused) >> unused).collect();
    let block = Block {
        sample_rate: 48_000,
        bits_per_sample: bits,
        channels: channels as u8,
        len,
        samples: &ints,
    };
    let mut out = Vec::new();
    let depth = mix.integers(&block, &mut out);
    assert_eq!(out.len(), len * mix.channels());
    let top = 1i64 << (depth - 1);
    assert!(out.iter().all(|&s| (-top..top).contains(&i64::from(s))));
    let floats: Vec<f32> = words.iter().map(|&w| f32::from_bits(w as u32)).collect();
    let block = FloatBlock {
        sample_rate: 48_000,
        channels: channels as u8,
        len,
        samples: &floats,
    };
    let mut out = Vec::new();
    mix.floats(&block, &mut out);
    assert_eq!(out.len(), len * mix.channels());
    if floats.iter().all(|x| x.abs() < 1e30) {
        assert!(out.iter().all(|x| x.is_finite()));
    }
});
