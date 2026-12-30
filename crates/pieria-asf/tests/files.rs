//! Reads the files `tests/files/make.sh` made with ffmpeg, and checks what Pieria finds against
//! what ffprobe reports for the same files: every packet's stream, time, size, place and keyframe
//! flag, and when H.264's keyframes are shown.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_asf::{Asf, ShownOrder, each_frame, keyframe_before, keyframes, read, read_index};
use pieria_core::Limits;

const FILES: [&str; 15] = [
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
    "objects.wmv",
    "widths.wmv",
    "alone.wmv",
    "several.wma",
    "spread.wma",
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

/// The data of each frame of stream `stream` of the file.
fn data_of(name: &str, stream: usize) -> Vec<Vec<u8>> {
    let (data, asf) = open(name);
    let mut out = Vec::new();
    each_frame(
        data.as_slice(),
        &asf,
        &[stream],
        0,
        &Limits::default(),
        |f| {
            out.push(f.data);
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    out
}

#[test]
fn a_file_laid_out_otherwise_holds_the_same_data() {
    // The stream described inside its details comes first of objects.wmv's.
    for (name, stream, from, its) in [
        ("objects.wmv", 0, "wmv1-mp3-ac3.wmv", 1),
        ("objects.wmv", 1, "wmv1-mp3-ac3.wmv", 2),
        ("objects.wmv", 2, "wmv1-mp3-ac3.wmv", 0),
        ("widths.wmv", 0, "msmpeg4-wmav1.wmv", 0),
        ("widths.wmv", 1, "msmpeg4-wmav1.wmv", 1),
        ("alone.wmv", 0, "msmpeg4-wmav1.wmv", 0),
        ("alone.wmv", 1, "msmpeg4-wmav1.wmv", 1),
        ("several.wma", 0, "mp3.wma", 0),
        ("spread.wma", 0, "wmv1-mp3-ac3.wmv", 2),
    ] {
        let found = data_of(name, stream);
        assert!(!found.is_empty(), "{name}");
        assert_eq!(found, data_of(from, its), "{name} stream {stream}");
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
    // Objects before it are passed over.
    let (data, asf) = open("objects.wmv");
    assert!(
        read_index(data.as_slice(), &asf, &limits)
            .unwrap()
            .is_some()
    );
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

/// The frames of the file's first stream, from its packet number `from`: when each is decoded and
/// shown, and whether it's a keyframe, in decode order.
fn shown(name: &str, from: u64) -> Vec<(i64, i64, bool)> {
    let (data, asf) = open(name);
    let limits = Limits::default();
    let mut order = ShownOrder::new(data.as_slice(), &asf, 0, from == 0, &limits).unwrap();
    let mut out = Vec::new();
    each_frame(data.as_slice(), &asf, &[0], from, &limits, |f| {
        out.extend(order.push(f));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out.extend(order.finish());
    out.iter()
        .map(|s| (s.frame.time, s.time, s.frame.keyframe))
        .collect()
}

#[test]
fn every_frame_is_shown_when_ffmpegs_decoder_shows_it() {
    let all = String::from_utf8(bytes("expected-frames.txt")).unwrap();
    assert_eq!(all.lines().count(), 15);
    for line in all.lines() {
        let mut words = line.split(' ');
        let name = words.next().unwrap();
        let expected: Vec<Option<i64>> = words.map(|w| w.parse().ok()).collect();
        let mut times: Vec<i64> = shown(&format!("shown/{name}"), 0)
            .iter()
            .map(|t| t.1)
            .collect();
        times.sort_unstable();
        assert_eq!(times.len(), expected.len(), "{name}");
        if name == "mpeg4-packed.wmv" {
            // ffmpeg gives the B-frames of one packet one time; they're a frame apart.
            let steps: Vec<i64> = (1..=24).map(|n| n * 40).collect();
            assert_eq!(times, steps);
            continue;
        }
        for (n, (time, expected)) in times.iter().zip(&expected).enumerate() {
            // ffprobe times no frame past the last packet; they go on at the stream's pace.
            let past = times[n.saturating_sub(1)] + if name.starts_with("vc1") { 20 } else { 40 };
            assert_eq!(*time, expected.unwrap_or(past), "{name} {n}");
        }
    }
}

#[test]
fn frames_from_a_later_keyframe_are_shown_when_they_are_from_the_start() {
    for name in [
        "h264",
        "h264-silent",
        "hevc",
        "mpeg4",
        "mpeg4-none",
        "mpeg2",
        "mpeg1",
        "vp8",
    ] {
        let name = format!("shown/{name}.wmv");
        let (data, asf) = open(&name);
        let limits = Limits::default();
        let whole = shown(&name, 0);
        let keys = keyframes(data.as_slice(), &asf, 0, &limits).unwrap();
        assert_eq!(keys.len(), 3, "{name}");
        for key in &keys {
            // Other frames can come before it in its packet.
            let mut order =
                ShownOrder::new(data.as_slice(), &asf, 0, key.decode == 0, &limits).unwrap();
            let mut later = Vec::new();
            let from = asf.packet_at(key.offset);
            each_frame(data.as_slice(), &asf, &[0], from, &limits, |f| {
                if f.time >= key.decode {
                    later.extend(order.push(f));
                }
                Ok(ControlFlow::Continue(()))
            })
            .unwrap();
            later.extend(order.finish());
            let later: Vec<_> = later
                .iter()
                .map(|s| (s.frame.time, s.time, s.frame.keyframe))
                .collect();
            let expected: Vec<_> = whole
                .iter()
                .filter(|f| f.0 >= key.decode)
                .copied()
                .collect();
            assert_eq!(later, expected, "{name}");
        }
    }
}

#[test]
fn the_keyframe_shown_by_a_time_is_found() {
    for name in [
        "h264-aac.wmv",
        "shown/mpeg4.wmv",
        "shown/mpeg2.wmv",
        "wmv2-wmav2.wmv",
    ] {
        let (data, asf) = open(name);
        let limits = Limits::default();
        let keys = keyframes(data.as_slice(), &asf, 0, &limits).unwrap();
        for ms in (-40..1300).step_by(20) {
            let found = keyframe_before(data.as_slice(), &asf, 0, ms, &limits).unwrap();
            let expected = keys.iter().rfind(|k| k.time <= ms).copied();
            assert_eq!(found, expected, "{name} {ms}");
        }
    }
}

#[test]
fn a_file_is_cut_short_where_its_packets_go_on_past_its_end() {
    for name in FILES {
        let (data, asf) = open(name);
        assert_eq!(asf.cut_short(data.as_slice(), &Ok(())), None, "{name}");
    }
    let (data, asf) = open("truncated.wmv");
    let end = data.len() as u64;
    assert_eq!(asf.cut_short(data.as_slice(), &Ok(())), Some(end));
    // Damage before the cut is none of it.
    let damaged = Err(pieria_core::Error::Truncated { at: end - 1 });
    assert_eq!(asf.cut_short(data.as_slice(), &damaged), None);
}

#[test]
fn keyframes_are_the_stored_frames_the_file_marks() {
    for name in ["shown/mpeg4-packed.wmv", "shown/mpeg2.wmv", "h264-aac.wmv"] {
        let (data, asf) = open(name);
        let limits = Limits::default();
        let mut marked = Vec::new();
        each_frame(data.as_slice(), &asf, &[0], 0, &limits, |f| {
            if f.keyframe {
                marked.push((f.offset, f.time));
            }
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        let keys = keyframes(data.as_slice(), &asf, 0, &limits).unwrap();
        let keys: Vec<(u64, i64)> = keys.iter().map(|k| (k.offset, k.decode)).collect();
        assert!(keys.len() > 1 && keys == marked, "{name}");
    }
}
