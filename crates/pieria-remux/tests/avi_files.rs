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

#[test]
fn frames_after_dropped_ones_are_never_shown_before_they_are_decoded() {
    // Five empty chunks after the second frame: the frames after them are stored five frames
    // later, but the B-frames among them are shown before the P-frame stored before the gap.
    let (packets, ..) = copy("h264-dropped.avi", None);
    let video: Vec<&Packet> = packets.iter().filter(|p| p.role == Role::Video).collect();
    assert_eq!(video.len(), 12);
    assert!(video.iter().all(|p| p.pts >= p.dts), "{video:?}");
    assert!(video.windows(2).all(|w| w[0].dts < w[1].dts));
}

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn list(kind: &[u8; 4], items: &[Vec<u8>]) -> Vec<u8> {
    chunk(b"LIST", &[kind.to_vec(), items.concat()].concat())
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// Motion JPEG at 25 fps, every frame a keyframe, and 16-bit mono PCM at 8 kHz, without an
/// index. The audio from 0.12 s on is stored before the frame shown at 0.12 s.
fn audio_ahead() -> Vec<u8> {
    let strh = |kind: &[u8; 4], rate: u32, size: u32| {
        chunk(
            b"strh",
            &[
                kind.to_vec(),
                vec![0; 16],
                words(&[1, rate, 0, 0, 0, 0, size]),
                vec![0; 8],
            ]
            .concat(),
        )
    };
    let video = list(
        b"strl",
        &[
            strh(b"vids", 25, 0),
            chunk(
                b"strf",
                &[
                    words(&[40, 64, 48]),
                    vec![1, 0, 24, 0],
                    b"MJPG".to_vec(),
                    vec![0; 20],
                ]
                .concat(),
            ),
        ],
    );
    let audio = list(
        b"strl",
        &[
            strh(b"auds", 8000, 2),
            chunk(
                b"strf",
                &[
                    vec![1, 0, 1, 0],
                    words(&[8000, 16000]),
                    vec![2, 0, 16, 0, 0, 0],
                ]
                .concat(),
            ),
        ],
    );
    let avih = chunk(
        b"avih",
        &words(&[40_000, 0, 0, 0, 5, 0, 2, 0, 64, 48, 0, 0, 0, 0]),
    );
    let frame = |n: u8| chunk(b"00dc", &[0xFF, 0xD8, n, 0]);
    let samples = |n: usize| chunk(b"01wb", &vec![0; 2 * n]);
    let movi = list(
        b"movi",
        &[
            frame(0),
            samples(800),
            frame(1),
            frame(2),
            samples(160),
            samples(640),
            frame(3),
            frame(4),
        ],
    );
    let riff = [b"AVI ".to_vec(), list(b"hdrl", &[avih, video, audio]), movi].concat();
    chunk(b"RIFF", &riff)
}

#[test]
fn a_copy_from_a_later_keyframe_takes_the_audio_shown_from_it() {
    let data = audio_ahead();
    let limits = Limits::default();
    let avi = pieria_avi::read(data.as_slice(), &limits).unwrap();
    let index = pieria_avi::read_index(data.as_slice(), &avi, &limits).unwrap();
    let file = File::Avi(&avi, &index);
    let tracks = Tracks {
        video: 0,
        audio: Some(1),
        reorder_frames: 0,
        frame_rate: (25, 1),
        audio_samples: None,
    };
    let copy = |start: Option<Start>| {
        let mut out = Vec::new();
        each_packet(data.as_slice(), &file, &tracks, start, &limits, |p| {
            out.push((p.role, p.pts));
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        out
    };
    // The frame shown at 0.12 s, 3 ticks of 25 Hz; audio at 8 kHz.
    let start = start_at(data.as_slice(), &file, 0, 3, &limits).unwrap();
    let later = copy(Some(start));
    let audio: Vec<i64> = later
        .iter()
        .filter(|p| p.0 == Role::Audio)
        .map(|p| p.1)
        .collect();
    assert_eq!(audio, [960]);
    let video: Vec<i64> = later
        .iter()
        .filter(|p| p.0 == Role::Video)
        .map(|p| p.1)
        .collect();
    assert_eq!(video, [3, 4]);
    assert_eq!(copy(None).len(), 8);
}

#[test]
fn hevc_frames_are_shown_in_the_order_ffmpegs_decoder_shows_them() {
    for name in ["hevc-mp3.avi", "hevc-aac.avi"] {
        let (packets, offsets, scale) = copy(name, None);
        let video: Vec<&Packet> = packets.iter().filter(|p| p.role == Role::Video).collect();
        // Decoded two frames earlier than stored: x265's streams may reorder two.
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
    }
}

#[test]
fn an_hevc_copy_from_a_cra_keyframe_leaves_out_its_rasl_pictures() {
    // hevc-mp3.avi's second keyframe, a CRA picture decoded fourth, is shown seventh (6 ticks
    // of 1/25 s), after the three RASL pictures decoded after it, which a decoder starting at
    // it can't decode: the copy from it leaves them out, and gives the full copy's frames from
    // the keyframe on, shown at the same times. Its decode times start afresh, as a copy from
    // a later keyframe's do for Matroska.
    let (all, ..) = copy("hevc-mp3.avi", None);
    let (later, ..) = copy("hevc-mp3.avi", Some(6));
    let video = |p: &[Packet], from: i64| -> Vec<(i64, usize)> {
        p.iter()
            .filter(|p| p.role == Role::Video && p.pts >= from)
            .map(|p| (p.pts, p.data.len()))
            .collect()
    };
    let first = later.iter().find(|p| p.role == Role::Video).unwrap();
    assert!(first.keyframe);
    assert_eq!(first.pts, 6);
    assert_eq!(video(&later, 0), video(&all, 6));
    assert_eq!(video(&later, 0).len(), 6, "frames 7 to 12");
    let decoded: Vec<&Packet> = later.iter().filter(|p| p.role == Role::Video).collect();
    assert!(decoded.windows(2).all(|w| w[0].dts < w[1].dts));
    assert!(decoded.iter().all(|p| p.pts >= p.dts));
}
