//! AVI files' sound: where it starts, where it stays after lost frames, and what a run from a later
//! segment gives.

use std::path::Path;

use super::lost_audio::frames;
use super::*;
use crate::testing::{crates, saved};

fn read(name: &str) -> Vec<u8> {
    std::fs::read(crates().join("pieria-audio/tests/files").join(name)).unwrap()
}

/// The place of `what` in `data`, from `from` on.
fn find(data: &[u8], what: &[u8], from: usize) -> Option<usize> {
    let mut windows = data[from..].windows(what.len());
    windows.position(|w| w == what).map(|at| from + at)
}

/// `data`, its audio stream's `dwStart` set to `start`.
fn starting(mut data: Vec<u8>, start: u32) -> Vec<u8> {
    let at = find(&data, b"auds", 0).unwrap() + 28;
    data[at..at + 4].copy_from_slice(&start.to_le_bytes());
    data
}

/// `data`, the audio chunks `lost` holding nothing that decodes.
fn holed(mut data: Vec<u8>, lost: std::ops::Range<usize>) -> Vec<u8> {
    let mut at = find(&data, b"movi", 0).unwrap();
    for n in 0..lost.end {
        at = find(&data, b"00wb", at).unwrap() + 4;
        let size = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        if lost.contains(&n) {
            data[at + 4..at + 4 + size].fill(0x55);
        }
        at += 4 + size;
    }
    data
}

#[test]
fn sound_starts_at_its_streams_own_start() {
    // A chunk of MP3 lasts 1,152 samples, 24 ms.
    let late = saved("avi-late.avi", &starting(read("mp3-glide.avi"), 25));
    let whole = saved("avi-whole.avi", &read("mp3-glide.avi"));
    for codec in ["aac", "flac", "alac"] {
        let [whole, late] = [&whole, &late].map(|p| frames(Path::new(&**p), codec, (&[0], 0)));
        assert_eq!(whole.len(), late.len(), "{codec}");
        for (w, l) in whole.iter().zip(&late) {
            assert_eq!(l.samples, w.samples + 28_800, "{codec}");
            assert!(l.data == w.data, "{codec}");
        }
    }
}

#[test]
fn a_later_run_gives_the_full_runs_bytes_from_avi() {
    let starts = [0, 1_500_000_000, 3_210_000_000, 4_500_000_000];
    let hole = saved("avi-holed.avi", &holed(read("mp3-glide.avi"), 40..60));
    let late = saved("avi-late-ramp.avi", &starting(read("pcm-ramp.avi"), 1000));
    let folder = crates().join("pieria-audio/tests/files");
    for path in [
        &folder.join("mp3-glide.avi"),
        &folder.join("pcm-ramp.avi"),
        Path::new(&*hole),
        Path::new(&*late),
    ] {
        for codec in ["aac", "flac", "alac"] {
            let full = frames(path, codec, (&starts, 0));
            for from in 1..starts.len() {
                let later = frames(path, codec, (&starts, from));
                assert!(!later.is_empty(), "{codec}, from {from}");
                assert!(full.ends_with(&later), "{path:?}, {codec}, from {from}");
            }
        }
    }
}

#[test]
fn sound_after_chunks_that_dont_decode_stays_in_step() {
    let whole = crates().join("pieria-audio/tests/files/mp3-glide.avi");
    let hole = saved("avi-holed-step.avi", &holed(read("mp3-glide.avi"), 40..60));
    let whole = frames(&whole, "alac", (&[0], 0));
    let holed = frames(Path::new(&*hole), "alac", (&[0], 0));
    let end = |frames: &[audio::AudioFrame]| frames.last().map(|f| (f.samples, f.lasts));
    assert_eq!(end(&holed), end(&whole));
    // Chunk 60 starts at sample 69,120, in frame 16 of 4,096 samples, and the first few
    // chunks after it take bits the lost ones held.
    assert_eq!(holed[19..], whole[19..]);
    assert_ne!(holed[12], whole[12]);
}

#[test]
fn a_file_with_its_parameter_sets_in_the_first_keyframe_alone_decodes_whole() {
    let files = crates().join("pieria-cli/tests/files");
    let path = files.join("h264-pyramid-176x144.avi");
    let mut bare = std::fs::read(&path).unwrap();
    // The bytes after the 40 of the video format's structure, as an encoder leaves them out.
    let format = find(&bare, b"strf", 0).unwrap() + 4;
    let size = u32::from_le_bytes(bare[format..format + 4].try_into().unwrap()) as usize;
    assert!(size > 40);
    bare[format + 4 + 40..format + 4 + size].fill(0);
    let bare = saved("avi-bare.avi", &bare);
    let (whole, _, _) = decoded_on_the_processor(&path);
    let (got, _, ended) = decoded_on_the_processor(Path::new(&*bare));
    assert_eq!(ended, Ok(24));
    assert_eq!(got, whole);
}
