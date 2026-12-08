//! Decodes the files `tests/files/make.sh` made, by both encoders, and compares them with both
//! black-box decoders' decodes as `tests/files/reference.py` sampled them: every channel's
//! length, its RMS and 48 samples.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_aac::Decoder;
use pieria_headers::aac::parse_adts;

/// A file decoded: each channel's samples, and the frames that failed.
fn decode(name: &str) -> (Vec<Vec<f32>>, usize) {
    decode_bytes(&read(name))
}

/// A test file's bytes.
fn read(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// An ADTS stream decoded, as [`decode`] does.
fn decode_bytes(data: &[u8]) -> (Vec<Vec<f32>>, usize) {
    let mut decoder = Decoder::from_adts(&parse_adts(data).unwrap()).unwrap();
    let mut channels: Vec<Vec<f32>> = Vec::new();
    let (mut at, mut failed) = (0, 0);
    while at < data.len() {
        let length = parse_adts(&data[at..]).unwrap().frame_length;
        match decoder.decode_adts(&data[at..]) {
            Ok((block, _)) => {
                channels.resize(usize::from(block.channels), Vec::new());
                for (c, out) in channels.iter_mut().enumerate() {
                    out.extend_from_slice(block.channel(c).unwrap());
                }
            }
            Err(_) => failed += 1,
        }
        at += length;
    }
    (channels, failed)
}

/// The reference lines: file, decoder, channel, length, RMS, samples.
fn references() -> Vec<(String, String, usize, usize, f64, Vec<f32>)> {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/reference.txt"),
    )
    .unwrap();
    text.lines()
        .map(|line| {
            let f: Vec<&str> = line.split(' ').collect();
            (
                f[0].to_owned(),
                f[1].to_owned(),
                f[2].parse().unwrap(),
                f[3].parse().unwrap(),
                f[4].parse().unwrap(),
                f[5..].iter().map(|s| s.parse().unwrap()).collect(),
            )
        })
        .collect()
}

#[test]
fn files_match_both_decoders() {
    let refs = references();
    let mut checked = 0;
    let mut decoded = std::collections::HashMap::new();
    for (file, decoder, channel, length, rms, points) in &refs {
        let (channels, failed) = decoded.entry(file.clone()).or_insert_with(|| decode(file));
        assert_eq!(*failed, 0, "{file}");
        let ours = &channels[*channel];
        assert_eq!(ours.len(), *length, "{file} {decoder}");
        // ffmpeg's decoder gives floats; AudioToolbox gives 16 bits, clipped at full scale. The
        // file with noise bands can't match sample for sample: its noise is random.
        let noise = file.contains("noise-bands");
        let tolerance = match (decoder.as_str(), noise) {
            (_, true) => 2e-4,
            ("aac", false) => 2e-6,
            _ => 3.1e-5,
        };
        let clip = |s: f32| {
            if decoder == "aac_at" {
                s.clamp(-1.0, 32767.0 / 32768.0)
            } else {
                s
            }
        };
        for (i, &want) in points.iter().enumerate() {
            let got = clip(ours[i * (length - 1) / (points.len() - 1)]);
            assert!(
                (got - want).abs() <= tolerance,
                "{file} {decoder} channel {channel} point {i}: {got} against {want}"
            );
        }
        let our_rms = (ours
            .iter()
            .map(|&s| f64::from(clip(s)).powi(2))
            .sum::<f64>()
            / ours.len() as f64)
            .sqrt();
        let rms_tolerance = if noise { 0.01 * rms } else { 2e-5 };
        assert!(
            (our_rms - rms).abs() <= rms_tolerance,
            "{file} {decoder} channel {channel}: RMS {our_rms} against {rms}"
        );
        checked += 1;
    }
    // Fourteen files, every channel against ffmpeg and all but the four-channel and 7350 Hz
    // files' against AudioToolbox.
    assert_eq!((decoded.len(), checked), (14, 75));
}

/// ADTS headers naming AAC SSR (profile 2, object type 3) over AAC LC frames: ffmpeg decodes
/// them sample for sample as under LC's headers (`docs/observations/aac-latm.md`), and so
/// does Pieria.
#[test]
fn aac_ssr_headers_decode_as_lc() {
    let name = "ff-mono-16k-clicks.aac";
    let mut data = read(name);
    let mut at = 0;
    while at < data.len() {
        let length = parse_adts(&data[at..]).unwrap().frame_length;
        data[at + 2] = (data[at + 2] & 0x3f) | (2 << 6);
        at += length;
    }
    assert_eq!(parse_adts(&data).unwrap().object_type, 3);
    let got = decode_bytes(&data);
    let want = decode(name);
    assert_eq!(got.1, 0);
    assert!(got.0 == want.0 && !want.0.is_empty());
}
