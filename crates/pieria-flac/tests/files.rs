//! Decodes every FLAC file `tests/files/make.sh` made with ffmpeg's and libFLAC's encoders and
//! craft.py, checking the audio against the MD5 of what the encoder was given, which STREAMINFO
//! carries. Every one of these files also decodes byte for byte as ffmpeg decodes it (compared
//! by hand, see the pull request).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use pieria_core::Limits;
use pieria_flac::{Decoded, FlacFile, Md5Check, each_block, read};

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(folder().join(name)).unwrap()
}

/// A file's description, every block's length, and what decoding said.
fn decode(name: &str) -> (FlacFile, Vec<usize>, Decoded) {
    let data = bytes(name);
    let file = read(&data[..], &Limits::default()).unwrap();
    let mut lengths = Vec::new();
    let decoded = each_block(&data[..], &file, &Limits::default(), true, |block| {
        lengths.push(block.len);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (file, lengths, decoded)
}

#[test]
fn every_file_decodes_to_the_audio_its_md5_describes() {
    let mut names: Vec<String> = std::fs::read_dir(folder())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".flac"))
        .collect();
    names.sort();
    // 47 from ffmpeg and craft.py, and 5 more where libFLAC's encoder was installed.
    assert!(names.len() >= 47, "{names:?}");
    for name in names {
        let (file, _, decoded) = decode(&name);
        assert_eq!(decoded.md5, Md5Check::Matches, "{name}");
        assert_eq!(Some(decoded.samples), file.info.total_samples, "{name}");
        assert_eq!(decoded.skipped, 0, "{name}");
    }
}

#[test]
fn channels_bit_depths_and_sample_rates_as_ffprobe_gives_them() {
    for n in [1, 3, 4, 5, 6, 7, 8] {
        let (file, _, _) = decode(&format!("channels-{n}.flac"));
        assert_eq!(file.info.channels, n);
    }
    for rate in [8000, 11025, 12000, 37800, 88200, 176400, 192000] {
        let (file, _, decoded) = decode(&format!("rate-{rate}.flac"));
        assert_eq!(file.info.sample_rate, rate);
        assert_eq!(decoded.samples, u64::from(rate) / 100);
    }
    for (name, bits) in [("bits-24.flac", 24), ("bits-32.flac", 32)] {
        assert_eq!(decode(name).0.info.bits_per_sample, bits);
    }
}

#[test]
fn block_sizes_common_uncommon_and_variable() {
    // ffprobe -show_frames: nb_samples.
    assert_eq!(decode("block-1000.flac").1, [1000, 1000, 205]);
    assert_eq!(decode("variable.flac").1, [1152, 1152, 576, 576, 576, 88]);
    assert_eq!(decode("escaped.flac").1, [1000, 1000, 1000, 1000, 3]);
}

#[test]
fn silence_decodes_to_zeros() {
    let data = bytes("silent.flac");
    let file = read(&data[..], &Limits::default()).unwrap();
    let mut samples = Vec::new();
    each_block(&data[..], &file, &Limits::default(), false, |block| {
        block.interleave(&mut samples);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(samples.len(), 2205 * 2);
    assert!(samples.iter().all(|&s| s == 0));
}

#[test]
fn padding_is_stepped_over_and_not_listed() {
    // ffmpeg writes a Vorbis comment and 8192 bytes of padding after STREAMINFO.
    let (file, _, _) = decode("level-5.flac");
    let kinds: Vec<u8> = file.metadata.iter().map(|m| m.kind).collect();
    assert_eq!(kinds, [4]);
    assert!(file.audio_at > 8192);
}

#[test]
fn libflacs_files_where_its_encoder_was_installed() {
    // libFLAC writes 4 bits as a depth only STREAMINFO gives (frame header code 0).
    let cases = [
        ("bits-4.flac", 4, None),
        ("bits-12.flac", 12, None),
        ("bits-20.flac", 20, None),
        ("bits-32-libflac.flac", 32, None),
        ("one-sample.flac", 16, Some(vec![1])),
        ("block-65535.flac", 4, Some(vec![65535])),
    ];
    for (name, bits, lengths) in cases {
        if !folder().join(name).exists() {
            continue;
        }
        let (file, got, _) = decode(name);
        assert_eq!(file.info.bits_per_sample, bits, "{name}");
        if let Some(lengths) = lengths {
            assert_eq!(got, lengths, "{name}");
        }
    }
}
