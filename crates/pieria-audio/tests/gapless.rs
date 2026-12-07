//! Apple's `iTunSMPB` note of priming and padding in MP4, against ffmpeg's cuts: which track it
//! counts for, fragmented movies, and the values ffmpeg ignores
//! (`docs/observations/m4a-gapless.md`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::each_block;
use pieria_core::Limits;

fn read(name: &str) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Samples per channel of stream `stream` of `data`.
fn samples(data: &[u8], stream: Option<usize>) -> u64 {
    each_block(data, stream, &Limits::default(), |_, _| {
        Ok(ControlFlow::Continue(()))
    })
    .unwrap()
    .samples
}

#[test]
fn the_note_counts_for_the_track_before_it() {
    // ffmpeg: 24,576 for the first track, untrimmed, and 22,050 for the second.
    let two = read("aac-apple-lc-two.m4a");
    assert_eq!(samples(&two, Some(0)), 24_576);
    assert_eq!(samples(&two, Some(1)), 22_050);
}

#[test]
fn a_fragmented_movie_drops_the_priming_alone() {
    // ffmpeg: 22,464, the 24,576 decoded less 2,112 of priming.
    assert_eq!(samples(&read("aac-apple-lc-frag.m4a"), None), 22_464);
}

#[test]
fn values_ffmpeg_ignores_are_ignored() {
    // Apple's LC file: 24,576 samples decoded, 2,112 of priming and 414 of padding.
    let clean = read("aac-apple-lc.m4a");
    let text = clean.windows(8).position(|w| w == b"iTunSMPB").unwrap();
    let fields = text
        + clean[text..]
            .windows(10)
            .position(|w| w == b" 00000000 ")
            .unwrap()
        + 10;
    let with = |priming: u32, padding: u32| {
        let mut data = clean.clone();
        data[fields..fields + 17]
            .copy_from_slice(format!("{priming:08X} {padding:08X}").as_bytes());
        samples(&data, None)
    };
    assert_eq!(with(2112, 414), 22_050);
    // Priming up to 16,383 counts; from 16,384 it's ignored, as is padding of the whole track
    // or more (ffmpeg, the same).
    assert_eq!(with(16_383, 414), 7_779);
    assert_eq!(with(16_384, 414), 24_162);
    assert_eq!(with(u32::MAX, 414), 24_162);
    assert_eq!(with(2112, u32::MAX), 22_464);
    assert_eq!(with(0, 24_576), 24_576);
    // Priming and padding that leave nothing: ffmpeg gives no samples, Pieria ignores the note
    // rather than succeed on no audio.
    assert_eq!(with(12_000, 12_576), 24_576);
}
