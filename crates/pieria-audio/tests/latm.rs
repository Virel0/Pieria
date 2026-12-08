//! AAC in LATM through the audio jobs, in transport streams and Matroska, against ffmpeg's
//! decode of the same frames: `tests/files/make.sh` made the files, and checked that ffmpeg
//! decodes each to exactly what it decodes the frames' ADTS file to, so that file's decode is
//! the reference here, every sample of it.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block};
use pieria_core::{Error, Limits};
use pieria_probe::Codec;
use pieria_probe::speakers::{C, L, R};

fn here(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

fn aac_files(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-aac/tests/files")
        .join(name)
}

/// A stream decoded whole: its codec, rate, its channels' speakers, and its samples
/// interleaved.
type Decoded = (Codec, u32, Vec<u32>, Vec<f32>);

fn decode(path: PathBuf) -> Result<Decoded, Error> {
    let data = std::fs::read(path).unwrap();
    let mut rate = 0;
    let mut order = Vec::new();
    let mut samples = Vec::new();
    let done = each_block(
        data.as_slice(),
        None,
        &Limits::default(),
        |audio, speakers| {
            let Audio::Float(b) = audio else {
                panic!("AAC decodes to floats")
            };
            assert!(rate == 0 || rate == b.sample_rate, "the rate changed");
            rate = b.sample_rate;
            order = speakers.to_vec();
            for i in 0..b.len {
                for c in 0..usize::from(b.channels) {
                    samples.push(b.channel(c).unwrap()[i]);
                }
            }
            Ok(ControlFlow::Continue(()))
        },
    )?;
    Ok((done.codec, rate, order, samples))
}

fn floats(path: PathBuf) -> Vec<f32> {
    std::fs::read(path)
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

#[test]
fn every_sample_matches_ffmpegs() {
    for (name, reference, rate, speakers) in [
        // Version 1, its config padded, every fourth element, the first two before it, with
        // a CRC, other data and payload lengths two bytes short.
        (
            "latm-he-v1.ts",
            "at-he-stereo-48k-clicks",
            48_000,
            &[L, R][..],
        ),
        // HE-AAC's explicit form, in Matroska.
        (
            "latm-he-explicit.mka",
            "at-he-stereo-48k-clicks",
            48_000,
            &[L, R],
        ),
        // Parametric stereo, frame length type 1.
        (
            "latm-hev2-fixed.ts",
            "at-hev2-stereo-44k-sine",
            44_100,
            &[L, R],
        ),
        // A mono core with SBR, its first element before the first config.
        ("latm-he-mono.ts", "at-he-mono-44k-chirp", 44_100, &[L, R]),
        ("latm-he-mono.mka", "at-he-mono-44k-chirp", 44_100, &[L, R]),
        // AAC LC, version 1.
        ("latm-lc.ts", "latm-lc", 8_000, &[C]),
    ] {
        let want = if reference == "latm-lc" {
            floats(here("latm-lc-ffmpeg.f32"))
        } else {
            floats(aac_files(&format!("{reference}-ffmpeg.f32")))
        };
        let (codec, got_rate, order, got) = decode(here(name)).unwrap();
        assert_eq!(
            (codec, got_rate, order.as_slice()),
            (Codec::AacLatm, rate, speakers),
            "{name}"
        );
        assert_eq!(got.len(), want.len(), "{name}");
        let peak = want.iter().fold(0.0f32, |p, v| p.max(v.abs()));
        let largest = want
            .iter()
            .zip(&got)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(largest <= 1e-5 * peak, "{name}: {largest} of {peak}");
    }
}

#[test]
fn ffmpegs_own_latm_decodes_as_its_adts() {
    // The same frames as aac.ts, ADTS there: ffmpeg decodes all three alike.
    let (_, rate, order, adts) = decode(here("aac.ts")).unwrap();
    for name in ["aac-latm.ts", "aac-latm.mka"] {
        let (codec, got_rate, got_order, got) = decode(here(name)).unwrap();
        assert_eq!(codec, Codec::AacLatm, "{name}");
        assert_eq!((got_rate, &got_order), (rate, &order), "{name}");
        assert!(got == adts, "{name}");
    }
}

#[test]
fn several_subframes_decode_where_ffmpeg_decodes_them() {
    // Two frames to an element: ffmpeg reads the first payload alone and refuses every element
    // whose second is longer than 32 bytes, decoding one frame of this file.
    let (_, _, _, got) = decode(here("latm-subframes.ts")).unwrap();
    assert_eq!(got.len(), 1024 * 2);
}
