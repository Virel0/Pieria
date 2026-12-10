//! Copies `pieria-avi`'s test files, made by its `tests/files/make.sh`, and checks the frames'
//! times against ffmpeg's decoder: AVI stores no presentation times, and ffmpeg's own copies of
//! these files keep the frames' decode order as their presentation order, so its decoder, which
//! shows each frame by its picture order count, is the reference.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::HashMap;
use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_remux::{File, Packet, Role, Start, Tracks, clocks, each_packet, start_at};

fn path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-avi/tests/files")
        .join(name)
}

/// Every packet of a copy of `name`'s video and audio, from the start or from the keyframe shown
/// at `start` (in the video's ticks), and
/// where each video frame's data starts in the file, by its decode time in frames.
fn copy(name: &str, start: Option<i64>) -> (Vec<Packet>, HashMap<u64, u64>, i64) {
    let source = std::fs::File::open(path(name)).unwrap();
    let limits = Limits::default();
    let avi = pieria_avi::read(&source, &limits).unwrap();
    let index = pieria_avi::read_index(&source, &avi, &limits).unwrap();
    let mut offsets = HashMap::new();
    pieria_avi::each_chunk(&source, &avi, &index, &[0], 0, &limits, |c| {
        offsets.insert(c.time, c.offset);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let file = File::Avi(&avi, &index);
    let tracks = Tracks {
        video: 0,
        audio: Some(1),
        reorder_frames: 0,
        frame_rate: (1, 1),
        audio_samples: None,
    };
    let scale = i64::from(avi.streams[0].scale);
    assert_eq!(
        clocks(&file, &tracks).unwrap().0.timescale,
        avi.streams[0].rate
    );
    let start: Option<Start> = start.map(|pts| start_at(&source, &file, 0, pts, &limits).unwrap());
    let mut packets = Vec::new();
    each_packet(&source, &file, &tracks, start, &limits, |p| {
        packets.push(p);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (packets, offsets, scale)
}

fn shown(name: &str) -> Vec<u64> {
    let all = std::fs::read_to_string(path("expected-shown.txt")).unwrap();
    let line = all.lines().find(|l| l.starts_with(name)).unwrap();
    line.split(' ')
        .skip(1)
        .map(|n| n.parse().unwrap())
        .collect()
}

#[test]
fn h264_frames_are_shown_in_the_order_ffmpegs_decoder_shows_them() {
    for name in ["h264-mp3.avi", "h264-aac.avi"] {
        let (packets, offsets, scale) = copy(name, None);
        let video: Vec<&Packet> = packets.iter().filter(|p| p.role == Role::Video).collect();
        // Decoded two frames earlier than stored, as each stream holds back two.
        let window = 2;
        assert!(video.windows(2).all(|w| w[0].dts < w[1].dts), "{name}");
        assert!(video.iter().all(|p| p.pts >= p.dts), "{name}");
        let mut by_pts = video.clone();
        by_pts.sort_by_key(|p| p.pts);
        let pts: Vec<i64> = by_pts.iter().map(|p| p.pts / scale).collect();
        assert_eq!(pts, (0..video.len() as i64).collect::<Vec<_>>(), "{name}");
        let order: Vec<u64> = by_pts
            .iter()
            .map(|p| offsets[&u64::try_from(p.dts / scale + window).unwrap()])
            .collect();
        assert_eq!(order, shown(name), "{name}");
        // Frames as MP4 stores them: each NAL unit after its 4-byte length.
        let first = &video[0].data;
        let len = u32::from_be_bytes(first[..4].try_into().unwrap()) as usize;
        assert!(len + 4 <= first.len());
    }
}

#[test]
fn audio_keeps_the_times_it_is_stored_at() {
    // ffprobe: 20 MP3 packets at pts 0 to 19 in ticks of 1152 samples, 32 of 1225 at 1225 Hz.
    let (packets, _, _) = copy("h264-mp3.avi", None);
    let audio: Vec<i64> = packets
        .iter()
        .filter(|p| p.role == Role::Audio)
        .map(|p| p.pts)
        .collect();
    assert_eq!(audio, (0..20).map(|n| n * 32).collect::<Vec<_>>());
}

#[test]
fn a_copy_from_a_later_keyframe_gives_the_same_frames_from_there() {
    // The second keyframe of h264-aac.avi is its ninth frame, shown at 8 × 1001 ticks of 30 kHz.
    let (all, ..) = copy("h264-aac.avi", None);
    let (later, ..) = copy("h264-aac.avi", Some(8 * 1001));
    let video = |p: &[Packet], from: i64| -> Vec<(i64, i64, usize)> {
        p.iter()
            .filter(|p| p.role == Role::Video && p.pts >= from)
            .map(|p| (p.pts, p.dts, p.data.len()))
            .collect()
    };
    let first = later.iter().find(|p| p.role == Role::Video).unwrap();
    assert!(first.keyframe);
    assert_eq!(video(&later, 0), video(&all, first.pts));
}
