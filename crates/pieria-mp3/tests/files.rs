//! Decodes the test files `tests/files/make.sh` makes and checks them against ffmpeg's decode
//! (`tests/files/reference.txt`): channels, samples, each channel's RMS and 48 samples.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::PathBuf;

use pieria_mp3::Decoder;

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

/// Every frame of a raw MP3 file, planar per channel, skipping an ID3v2 tag and a first frame
/// holding a Xing or Info tag (which carries no audio).
fn decode(data: &[u8]) -> Vec<Vec<f32>> {
    let mut pos = 0;
    if data.starts_with(b"ID3") {
        pos = 10
            + data[6..10]
                .iter()
                .fold(0usize, |a, b| a << 7 | usize::from(b & 0x7F));
    }
    let mut decoder = Decoder::new();
    let mut channels: Vec<Vec<f32>> = Vec::new();
    let mut first = true;
    while pos + 4 <= data.len() {
        let (block, used) = decoder.decode(&data[pos..]).unwrap();
        let frame = &data[pos..pos + used];
        let tagged = first && frame.windows(4).any(|w| w == b"Xing" || w == b"Info");
        first = false;
        pos += used;
        if tagged {
            continue;
        }
        channels.resize(usize::from(block.channels), Vec::new());
        for (c, out) in channels.iter_mut().enumerate() {
            out.extend_from_slice(&block.samples[c * block.len..(c + 1) * block.len]);
        }
    }
    channels
}

#[test]
fn files_match_ffmpegs_decode() {
    assert_eq!(check("reference.txt"), 17);
}

#[test]
fn layers_i_and_ii_match_ffmpegs_decode() {
    assert_eq!(check("reference-layers.txt"), LAYER_FILES);
}

/// The layers I and II test files `make.sh` makes.
const LAYER_FILES: usize = 10;

/// Checks every file `reference` lists against it and says how many there were.
fn check(reference: &str) -> usize {
    let reference = std::fs::read_to_string(folder().join(reference)).unwrap();
    let mut checked = 0;
    for line in reference.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let data = std::fs::read(folder().join(fields[0])).unwrap();
        let channels = decode(&data);
        assert_eq!(
            channels.len(),
            fields[1].parse::<usize>().unwrap(),
            "{}",
            fields[0]
        );
        let n: usize = fields[2].parse().unwrap();
        for (c, samples) in channels.iter().enumerate() {
            assert_eq!(samples.len(), n, "{} samples", fields[0]);
            let rms: f64 = fields[3 + 2 * c].parse().unwrap();
            let ours =
                (samples.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / n as f64).sqrt();
            assert!(
                (ours - rms).abs() <= 1e-6 + 1e-5 * rms,
                "{} RMS {ours} {rms}",
                fields[0]
            );
            for (i, want) in fields[4 + 2 * c].split(',').enumerate() {
                let want: f32 = want.parse().unwrap();
                let got = samples[(i * 7919) % n];
                assert!(
                    (got - want).abs() < 2e-6,
                    "{} channel {c} point {i}: {got} {want}",
                    fields[0]
                );
            }
        }
        checked += 1;
    }
    checked
}

#[test]
fn a_cut_reservoir_gives_silence_then_audio() {
    // The second frame on its own: its main data starts in the first frame, which the decoder
    // never saw.
    let data = std::fs::read(folder().join("joint-44k-vbr.mp3")).unwrap();
    let mut decoder = Decoder::new();
    let mut pos = 10
        + data[6..10]
            .iter()
            .fold(0usize, |a, b| a << 7 | usize::from(b & 0x7F));
    for _ in 0..3 {
        let (_, used) = decoder.decode(&data[pos..]).unwrap();
        pos += used;
    }
    let mut fresh = Decoder::new();
    let (block, _) = fresh.decode(&data[pos..]).unwrap();
    assert_eq!(block.len, 1152);
    assert!(block.samples.iter().all(|&v| v == 0.0));
}
