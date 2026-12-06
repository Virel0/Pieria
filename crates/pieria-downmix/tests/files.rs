//! Folds down the sources `tests/files/make.sh` makes and checks the result against what
//! ffmpeg made of them with Melete's options: integers within one step, as ffmpeg's 16-bit
//! weights for the centre of 5.1 and 7.1 differ from the rounded ones by one 32768th; floats
//! within two units in the last place.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::Audio;
use pieria_core::Limits;
use pieria_core::audio::{Block, FloatBlock};
use pieria_downmix::{Downmix, Layout, Levels};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

/// A source's samples, planar, as integers or floats, its bit depth and its speakers.
struct Source {
    ints: Vec<i32>,
    floats: Vec<f32>,
    bits: u8,
    channels: u8,
    len: usize,
    speakers: Vec<u32>,
}

fn read(name: &str) -> Source {
    let file = std::fs::File::open(folder().join(name)).unwrap();
    let mut s = Source {
        ints: Vec::new(),
        floats: Vec::new(),
        bits: 0,
        channels: 0,
        len: 0,
        speakers: Vec::new(),
    };
    pieria_audio::each_block(&file, None, &Limits::default(), |audio, speakers| {
        // Each file is short enough to come in one block.
        match audio {
            Audio::Int(b) => {
                s.ints = b.samples.to_vec();
                (s.bits, s.channels, s.len) = (b.bits_per_sample, b.channels, b.len);
            }
            Audio::Float(b) => {
                s.floats = b.samples.to_vec();
                (s.channels, s.len) = (b.channels, b.len);
            }
        }
        s.speakers = speakers.to_vec();
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!(s.len, 400, "{name}");
    s
}

/// ffmpeg's output, interleaved: 16- or 32-bit integers, or floats.
fn expected(name: &str, width: usize, float: bool) -> Vec<f64> {
    let bytes = std::fs::read(folder().join(name)).unwrap();
    bytes
        .chunks_exact(width)
        .map(|b| match width {
            2 => f64::from(i16::from_le_bytes([b[0], b[1]])),
            _ if float => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            _ => f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        })
        .collect()
}

/// Checks planar `got` against interleaved `want` within `tolerance`, or for floats
/// (`tolerance` 0) within two units in the last place of an `f32` the size of the larger of
/// the sample and 1.
fn compare(name: &str, got: &[f64], want: &[f64], channels: usize, tolerance: f64) {
    let len = got.len() / channels;
    assert_eq!(want.len(), got.len(), "{name}");
    let mut worst = 0f64;
    for c in 0..channels {
        for i in 0..len {
            let w = want[i * channels + c];
            let allowed = if tolerance > 0.0 {
                tolerance
            } else {
                w.abs().max(1.0) * f64::powi(2.0, -22)
            };
            worst = worst.max((got[c * len + i] - w).abs() / allowed);
        }
    }
    assert!(worst <= 1.0, "{name}: off by {worst} of what's allowed");
}

fn ints(name: &str, out: &str, to: Layout) {
    let s = read(name);
    let mix = Downmix::new(&s.speakers, to, Levels::DEFAULT, true).unwrap();
    let block = Block {
        sample_rate: 8000,
        bits_per_sample: s.bits,
        channels: s.channels,
        len: s.len,
        samples: &s.ints,
    };
    let mut got = Vec::new();
    let depth = mix.integers(&block, &mut got);
    // ffmpeg's 32-bit output, brought to the 24 bits its ALAC encoder keeps.
    let down = if depth == 24 { 8 } else { 0 };
    let want: Vec<f64> = expected(out, if depth == 16 { 2 } else { 4 }, false)
        .into_iter()
        .map(|v| f64::from((v as i32) >> down))
        .collect();
    let got: Vec<f64> = got.into_iter().map(f64::from).collect();
    compare(out, &got, &want, mix.channels(), 1.0);
}

fn floats(name: &str, out: &str, to: Layout, levels: Levels, normalize: bool) {
    let s = read(name);
    let mix = Downmix::new(&s.speakers, to, levels, normalize).unwrap();
    let floats: Vec<f32> = if s.floats.is_empty() {
        // ffmpeg takes 16-bit samples as their 32768ths.
        s.ints.iter().map(|&x| x as f32 / 32768.0).collect()
    } else {
        s.floats.clone()
    };
    let block = FloatBlock {
        sample_rate: 8000,
        channels: s.channels,
        len: s.len,
        samples: &floats,
    };
    let mut got = Vec::new();
    mix.floats(&block, &mut got);
    let got: Vec<f64> = got.into_iter().map(f64::from).collect();
    compare(out, &got, &expected(out, 4, true), mix.channels(), 0.0);
}

#[test]
fn integers_fold_down_as_ffmpeg_folds_them() {
    ints("s16-51.wav", "s16-51.ac2", Layout::Stereo);
    ints("s16-71.wav", "s16-71.ac2", Layout::Stereo);
    ints("s16-40.wav", "s16-40.ac2", Layout::Stereo);
    ints("s16-71.wav", "s16-71.ac6", Layout::Surround51);
    ints("s24-51.wav", "s24-51.ac2", Layout::Stereo);
}

#[test]
fn floats_fold_down_as_ffmpeg_folds_them() {
    let melete = Levels {
        centre: 1.0,
        surround: 0.707,
        lfe: 0.316,
    };
    floats(
        "f32-51.wav",
        "f32-51.ac2",
        Layout::Stereo,
        Levels::DEFAULT,
        false,
    );
    floats(
        "s16-51.wav",
        "s16-51.ac1",
        Layout::Mono,
        Levels::DEFAULT,
        false,
    );
    floats(
        "f32-71.wav",
        "f32-71.ac1",
        Layout::Mono,
        Levels::DEFAULT,
        false,
    );
    floats("f32-51.wav", "f32-51.melete", Layout::Stereo, melete, true);
    floats("f32-71.wav", "f32-71.melete", Layout::Stereo, melete, true);
    floats(
        "f32-71.wav",
        "f32-71.side51",
        Layout::Side51,
        Levels::DEFAULT,
        false,
    );
    floats(
        "f32-61.wav",
        "f32-61.side51",
        Layout::Side51,
        Levels::DEFAULT,
        false,
    );
}
