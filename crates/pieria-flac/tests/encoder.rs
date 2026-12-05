//! Encodes the audio of every FLAC file `tests/files/make.sh` made (ffmpeg's and libFLAC's
//! encodes of tones and noise, 4 to 32 bits, 1 to 8 channels, 8 to 192 kHz) at several levels,
//! and decodes the result with Pieria's decoder: every sample must come back, and STREAMINFO's
//! MD5 must match the original file's, which its encoder took from the same audio. The same
//! files encoded and decoded by ffmpeg and libFLAC are compared in the pull request.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use pieria_core::Limits;
use pieria_core::audio::Block;
use pieria_flac::{
    Encoder, Md5Check, STREAMINFO_AT, Settings, each_block, file_header, read, stream_info_block,
};
use pieria_headers::flac::StreamInfo;

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

/// A FLAC file's STREAMINFO and every block of its audio, planar.
fn decode(data: &[u8]) -> (StreamInfo, Vec<Vec<i32>>, Md5Check) {
    let file = read(data, &Limits::default()).unwrap();
    let mut blocks = Vec::new();
    let decoded = each_block(data, &file, &Limits::default(), true, |b| {
        blocks.push(b.samples.to_vec());
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (file.info, blocks, decoded.md5)
}

/// A native FLAC file of `blocks` (planar, `channels` each) at `level`, with a tag, its final
/// STREAMINFO written over the first.
fn encode(info: &StreamInfo, blocks: &[Vec<i32>], level: u8, block_size: u16) -> Vec<u8> {
    let mut settings = Settings::new(info.sample_rate, info.channels, info.bits_per_sample);
    settings.level = level;
    settings.block_size = block_size;
    let mut encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let mut out = file_header(&encoder.stream_info(), &[("TITLE", "tone")], 64).unwrap();
    for samples in blocks {
        let block = Block {
            sample_rate: info.sample_rate,
            bits_per_sample: info.bits_per_sample,
            channels: info.channels,
            len: samples.len() / usize::from(info.channels),
            samples,
        };
        encoder
            .push(&block, |f| {
                out.extend_from_slice(f.data);
                Ok(())
            })
            .unwrap();
    }
    let last = encoder
        .finish(|f| {
            out.extend_from_slice(f.data);
            Ok(())
        })
        .unwrap();
    let at = STREAMINFO_AT as usize;
    out[at..at + 34].copy_from_slice(&stream_info_block(&last));
    out
}

/// Every channel's samples, one after another.
fn channels(blocks: &[Vec<i32>], count: u8) -> Vec<Vec<i32>> {
    let count = usize::from(count);
    (0..count)
        .map(|c| {
            blocks
                .iter()
                .flat_map(|b| b.chunks(b.len() / count).nth(c).unwrap().to_vec())
                .collect()
        })
        .collect()
}

#[test]
fn every_test_file_encodes_and_decodes_back_to_the_same_audio() {
    let mut names: Vec<String> = std::fs::read_dir(folder())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".flac"))
        .collect();
    names.sort();
    assert!(names.len() >= 47);
    for name in names {
        let original = std::fs::read(folder().join(&name)).unwrap();
        let (info, blocks, _) = decode(&original);
        for (level, block_size) in [(0, 4096), (5, 4096), (8, 4096), (5, 1000), (8, 16)] {
            let encoded = encode(&info, &blocks, level, block_size);
            let (back, decoded, md5) = decode(&encoded);
            let what = format!("{name} at level {level}, blocks of {block_size}");
            assert_eq!(md5, Md5Check::Matches, "{what}");
            assert_eq!(back.md5, info.md5, "{what}");
            assert_eq!(back.total_samples, info.total_samples, "{what}");
            assert_eq!(
                (back.sample_rate, back.channels, back.bits_per_sample),
                (info.sample_rate, info.channels, info.bits_per_sample),
                "{what}"
            );
            assert_eq!(
                channels(&decoded, info.channels),
                channels(&blocks, info.channels),
                "{what}"
            );
        }
    }
}

#[test]
fn higher_levels_make_files_no_larger() {
    let original = std::fs::read(folder().join("level-2.flac")).unwrap();
    let (info, blocks, _) = decode(&original);
    // The frames' bytes, metadata aside.
    let audio = |data: &[u8]| data.len() as u64 - read(data, &Limits::default()).unwrap().audio_at;
    let size = |level| audio(&encode(&info, &blocks, level, 4096));
    assert!(size(0) >= size(1) && size(1) >= size(2));
    // No larger than ffmpeg's own encode of the same audio at its level 2.
    assert!(
        size(2) <= audio(&original),
        "{} {}",
        size(2),
        audio(&original)
    );
}

#[test]
fn linear_prediction_makes_files_smaller() {
    let original = std::fs::read(folder().join("level-5.flac")).unwrap();
    let (info, blocks, _) = decode(&original);
    let audio = |data: &[u8]| data.len() as u64 - read(data, &Limits::default()).unwrap().audio_at;
    let size = |level| audio(&encode(&info, &blocks, level, 4096));
    assert!(size(2) > size(3));
    assert!(size(3) > size(8));
    // No larger than ffmpeg's own encode of the same audio at its level 5.
    assert!(
        size(5) <= audio(&original),
        "{} {}",
        size(5),
        audio(&original)
    );
}
