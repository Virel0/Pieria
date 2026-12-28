//! Reads the files `tests/files/make.sh` made with ffmpeg, and checks what Pieria finds against
//! what ffprobe reports for the same files: every packet's stream, time, size, place and keyframe
//! flag, and when H.264's keyframes are shown.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_asf::{Asf, each_frame, keyframes, read, read_index};
use pieria_core::Limits;

const FILES: [&str; 10] = [
    "h264-aac.wmv",
    "h264-from-mp4.wmv",
    "wmv2-wmav2.wmv",
    "wmv1-mp3-ac3.wmv",
    "mjpeg-pcm.wmv",
    "msmpeg4-wmav1.wmv",
    "mp3.wma",
    "vc1-main.wmv",
    "vc1-advanced.wmv",
    "pipe.wmv",
];

fn bytes(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

fn open(name: &str) -> (Vec<u8>, Asf) {
    let data = bytes(name);
    let asf = read(data.as_slice(), &Limits::default()).unwrap();
    (data, asf)
}

/// Every packet of the file as ffprobe lists them in expected.txt, each stream's in order.
fn expected(name: &str) -> Vec<String> {
    let all = String::from_utf8(bytes("expected.txt")).unwrap();
    let part = all
        .split("file ")
        .find_map(|part| part.strip_prefix(&format!("{name}\n")));
    by_stream(part.unwrap().lines().map(str::to_owned).collect())
}

/// Every frame Pieria reads from the file, as expected.txt lists packets.
fn frames(name: &str) -> Vec<String> {
    let (data, asf) = open(name);
    let all: Vec<usize> = (0..asf.streams.len()).collect();
    let mut out = Vec::new();
    each_frame(data.as_slice(), &asf, &all, 0, &Limits::default(), |f| {
        let key = if f.keyframe { "K" } else { "-" };
        let size = f.data.len();
        out.push(format!("{} {} {size} {} {key}", f.stream, f.time, f.offset));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    by_stream(out)
}

/// The frames of each stream in order: ffprobe hands frames out by when they start, and Pieria by
/// when they end.
fn by_stream(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| l.split(' ').next().map(str::to_owned));
    lines
}

#[test]
fn every_frame_matches_ffprobes_packet_in_every_file() {
    for name in FILES {
        assert_eq!(frames(name), expected(name), "{name}");
    }
}

#[test]
fn a_file_cut_short_gives_the_frames_of_its_whole_packets() {
    let size = bytes("truncated.wmv").len() as u64;
    let packet = u64::from(open("truncated.wmv").1.file.packet_size);
    // ffprobe also gives those of the last packet, whose end is missing.
    let whole: Vec<String> = expected("truncated.wmv")
        .into_iter()
        .filter(|l| l.split(' ').nth(3).unwrap().parse::<u64>().unwrap() + packet <= size)
        .collect();
    assert!(!whole.is_empty());
    assert_eq!(frames("truncated.wmv"), whole);
}

#[test]
fn keyframes_are_shown_when_ffmpegs_decoder_shows_them() {
    let all = String::from_utf8(bytes("expected-shown.txt")).unwrap();
    for line in all.lines() {
        let (name, times) = line.split_once(' ').unwrap();
        let (data, asf) = open(name);
        let found = keyframes(data.as_slice(), &asf, 0, &Limits::default()).unwrap();
        let found: Vec<String> = found.iter().map(|k| k.time.to_string()).collect();
        assert_eq!(found.join(" "), times, "{name}");
    }
}

#[test]
fn the_index_leads_to_the_keyframe_before_a_time() {
    let (data, asf) = open("wmv2-wmav2.wmv");
    let limits = Limits::default();
    let index = read_index(data.as_slice(), &asf, &limits).unwrap().unwrap();
    let keys = keyframes(data.as_slice(), &asf, 0, &limits).unwrap();
    for ms in [0i64, 500, 900, 1100] {
        let mut first = None;
        let from = index.packet_before(ms.unsigned_abs());
        // A frame before the keyframe may start in the same packet.
        each_frame(data.as_slice(), &asf, &[0], from, &limits, |f| {
            if !f.keyframe {
                return Ok(ControlFlow::Continue(()));
            }
            first = Some(f.offset);
            Ok(ControlFlow::Break(()))
        })
        .unwrap();
        let key = keys.iter().find(|k| Some(k.offset) == first).unwrap();
        // The first keyframe itself is decoded after the file starts.
        assert!(key.decode <= ms || *key == keys[0], "{ms}");
    }
    // Sound alone gets none, and a file written to a pipe doesn't say where its own is.
    for name in ["mp3.wma", "pipe.wmv"] {
        let (data, asf) = open(name);
        assert_eq!(
            read_index(data.as_slice(), &asf, &limits),
            Ok(None),
            "{name}"
        );
    }
}
