//! Reads the program streams `tests/files/make.sh` made with ffmpeg, and checks what Pieria finds
//! against what ffprobe reports for the same files.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_ts::ps::{NAVIGATION, ProgramStream, each_chunk, each_picture, read};

fn bytes(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

fn open(data: &[u8]) -> ProgramStream {
    read(data, &Limits::default()).unwrap()
}

/// Every stream's number, first time and latest time.
fn times(ps: &ProgramStream) -> Vec<(u16, Option<i64>, Option<i64>)> {
    ps.streams
        .iter()
        .map(|s| (s.id, s.first_pts, s.last_pts))
        .collect()
}

/// Every packet's time and length in stream `id`.
fn chunks(data: &[u8], ps: &ProgramStream, id: u16) -> Vec<(Option<i64>, usize)> {
    let mut out = Vec::new();
    each_chunk(data, ps, id, |c| {
        out.push((c.pts, c.data.len()));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn video_and_ac_3() {
    let data = bytes("ps-ac3.vob");
    let ps = open(&data);
    // ffprobe: streams 0x1e0 from 0.54 s (48600) and 0x80 from 0.534667 s (48120), lasting 0.92
    // and 0.8 s: to 127800 and a frame of 3600, and to 117240 and a frame of 2880.
    assert_eq!(
        times(&ps),
        [
            (0x1E0, Some(48_600), Some(127_800)),
            (0x80, Some(48_120), Some(117_240))
        ]
    );
    // The first AC-3 packet starts with a frame; the packets hold ffprobe's 32 frames of 256.
    assert_eq!(ps.streams[1].first[0].data[..2], [0x0B, 0x77]);
    let audio = chunks(&data, &ps, 0x80);
    assert_eq!(audio.iter().map(|c| c.1).sum::<usize>(), 32 * 256);
}

#[test]
fn times_go_on_across_the_clocks_wrap() {
    // ffprobe: from -0.383022 s, and -0.377689 s for the video, lasting as ps-ac3.vob does.
    let data = bytes("ps-wrap.vob");
    let ps = open(&data);
    let shift = |t: Option<i64>| t.map(|t| t - 48_600 - 33_992);
    let plain: Vec<_> = times(&open(&bytes("ps-ac3.vob")))
        .into_iter()
        .map(|(id, first, last)| (id, shift(first), shift(last)))
        .collect();
    assert_eq!(times(&ps), plain);
    assert_eq!(ps.streams[1].first_pts, Some(-34_472));
    let video = chunks(&data, &ps, 0x1E0);
    assert!(video.iter().any(|c| c.0 < Some(0)) && video.iter().any(|c| c.0 > Some(0)));
}

#[test]
fn navigation_packets_are_a_stream_and_other_private_data_is_not() {
    let ps = open(&bytes("ps-nav.mpg"));
    let ids: Vec<u16> = ps.streams.iter().map(|s| s.id).collect();
    assert_eq!(ids, [NAVIGATION, 0x1E0, 0x1C0]);
    assert_eq!(ps.streams[0].first_pts, None);
}

#[test]
fn dvds_numbers_in_private_stream_1() {
    let ps = open(&bytes("ps-audio.vob"));
    let ids: Vec<u16> = ps.streams.iter().map(|s| s.id).collect();
    assert_eq!(ids, [0xA0, 0xA1, 0x88, 0x1E0]);
    // LPCM's packets keep their three bytes of header; DTS's start at a frame.
    assert_eq!(ps.streams[0].first[0].data[1], 0x01);
    assert_eq!(ps.streams[1].first[0].data[1], 0x85);
    assert_eq!(ps.streams[2].first[0].data[..4], [0x7F, 0xFE, 0x80, 0x01]);
    let ps = open(&bytes("ps-subpictures.vob"));
    assert_eq!(ps.streams[1].id, 0x20);
    // A subpicture unit starts with its own length.
    assert_eq!(ps.streams[1].first[0].data[..2], [0x01, 0x58]);
    assert_eq!(ps.streams[1].first_pts, Some(93_600));
}

#[test]
fn joined_files_go_on_from_the_end_of_the_first() {
    let one = bytes("ps-ac3.vob");
    let data = [&one[..], &one, &bytes("ps-wrap.vob")].concat();
    let ps = open(&data);
    // The first piece's audio ends last: at its latest packet's time, 117240, and the 8 frames of
    // 2880 a packet holds. The second's earliest time, its audio's, comes there.
    let (starts, video): (Vec<i64>, Vec<i64>) = (
        chunks(&data, &ps, 0x80)
            .iter()
            .filter_map(|c| c.0)
            .collect(),
        chunks(&data, &ps, 0x1E0)
            .iter()
            .filter_map(|c| c.0)
            .collect(),
    );
    let step = 117_240 + 8 * 2880 - 48_120;
    assert!(starts.contains(&(48_120 + step)) && starts.contains(&(48_120 + 2 * step)));
    assert_eq!(
        video.len(),
        3 * chunks(&one, &open(&one), 0x1E0)
            .iter()
            .filter(|c| c.0.is_some())
            .count()
    );
    assert!(video.is_sorted());
    assert_eq!(ps.streams[0].last_pts, Some(127_800 + 2 * step));
}

#[test]
fn a_restart_far_into_a_file_is_found() {
    // Past the 8 MiB read whole, between two looks: the same second over and over, each time a
    // second later, then once more from the start.
    let one = bytes("ps-ac3.vob");
    let mut data = Vec::new();
    let times = 700;
    for i in 0..times {
        data.extend(later(&one, i * 90_000));
    }
    let joined = data.len();
    data.extend(later(&one, 0));
    for i in 1..200 {
        data.extend(later(&one, i * 90_000));
    }
    let ps = open(&data);
    let mut restart = None;
    each_chunk(&data[..], &ps, 0x1E0, |c| {
        if c.offset >= joined as u64 {
            restart = restart.or(c.pts);
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let last = 127_800 + (times as i64 - 1) * 90_000;
    // The second piece's audio, 480 ticks before its video, starts where the first ended.
    assert_eq!(restart, Some(last + 10_800 + 480));
}

/// `data`'s packs and packets with every clock and time `ticks` later.
fn later(data: &[u8], ticks: u64) -> Vec<u8> {
    let mut out = data.to_vec();
    let shift = |b: &mut [u8]| {
        let t = (u64::from(b[0] >> 1 & 7) << 30)
            | (u64::from(b[1]) << 22)
            | (u64::from(b[2] >> 1) << 15)
            | (u64::from(b[3]) << 7)
            | u64::from(b[4] >> 1);
        let t = t + ticks;
        b[0] = b[0] & 0xF1 | ((t >> 30) as u8) << 1;
        b[1] = (t >> 22) as u8;
        b[2] = (t >> 14) as u8 | 1;
        b[3] = (t >> 7) as u8;
        b[4] = ((t << 1) as u8) | 1;
    };
    let mut at = 0;
    while at < out.len() {
        if out[at + 3] == 0xBA {
            let bits = out[at + 4..at + 10]
                .iter()
                .fold(0u64, |v, &b| v << 8 | u64::from(b));
            let t = ((bits >> 43 & 7) << 30 | (bits >> 27 & 0x7FFF) << 15 | bits >> 11 & 0x7FFF)
                + ticks;
            let kept = bits & !(7 << 43 | 0x7FFF << 27 | 0x7FFF << 11);
            let bits = kept | (t >> 30 & 7) << 43 | (t >> 15 & 0x7FFF) << 27 | (t & 0x7FFF) << 11;
            out[at + 4..at + 10].copy_from_slice(&bits.to_be_bytes()[2..]);
            at += 14;
            continue;
        }
        if matches!(out[at + 3], 0xBD | 0xE0) && out[at + 7] & 0x80 != 0 {
            shift(&mut out[at + 9..at + 14]);
            if out[at + 7] & 0x40 != 0 {
                shift(&mut out[at + 14..at + 19]);
            }
        }
        at += 6 + usize::from(u16::from_be_bytes([out[at + 4], out[at + 5]]));
    }
    out
}

#[test]
fn mpeg_1s_system_streams() {
    // ffprobe: 0x1e0 from 48600, 60 pictures at 25 a second; 0x1c0 from 47618, 19226 bytes.
    let data = bytes("mpeg1-video.mpg");
    let ps = open(&data);
    let mut shown = Vec::new();
    each_picture(&data[..], &ps, 0x1E0, &Limits::default(), |p| {
        shown.push(p.pts.unwrap());
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    shown.sort_unstable();
    let want: Vec<i64> = (0..60).map(|n| 48_600 + n * 3600).collect();
    assert_eq!(shown, want);
    let sound = chunks(&data, &ps, 0x1C0);
    assert_eq!(sound.iter().map(|c| c.1).sum::<usize>(), 19_226);
    assert_eq!(sound[0].0, Some(47_618));
    // Sound alone.
    let alone = open(&bytes("mpeg1-system.mpg"));
    assert_eq!(times(&alone)[0].0, 0x1C0);
}

#[test]
fn a_file_cut_anywhere_reads_or_fails_without_panicking() {
    let whole = bytes("ps-ac3.vob");
    for len in (0..whole.len()).step_by(7) {
        let result = read(&whole[..len], &Limits::default());
        // The first stream's packet starts at byte 2062, after a pack of padding, with 23 bytes
        // of header.
        assert_eq!(result.is_ok(), len >= 2062 + 23, "cut at {len}");
    }
}

/// Every frame's time, in the order they're shown, and the keyframes'.
fn frames(data: &[u8]) -> (Vec<i64>, Vec<i64>) {
    let ps = open(data);
    let (mut all, mut keys) = (Vec::new(), Vec::new());
    each_picture(data, &ps, 0x1E0, &Limits::default(), |p| {
        all.push(p.pts.unwrap());
        if p.keyframe {
            keys.push(p.pts.unwrap());
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    all.sort_unstable();
    (all, keys)
}

#[test]
fn every_frame_has_its_time_though_packets_give_few() {
    // ffprobe: 25 frames, 0.54 s to 1.5 s, 0.04 s apart, keyframes at 0.54, 1.02 and 1.5; the
    // second and third are in packets without a time.
    let one = bytes("ps-ac3.vob");
    let (all, keys) = frames(&one);
    assert_eq!(
        all,
        (0..25).map(|n| 48_600 + n * 3600).collect::<Vec<i64>>()
    );
    assert_eq!(keys, [48_600, 91_800, 135_000]);
    // ffprobe: from -0.377689 s, across the wrap.
    let (all, _) = frames(&bytes("ps-wrap.vob"));
    assert_eq!(
        all,
        (0..25).map(|n| n * 3600 - 33_992).collect::<Vec<i64>>()
    );
    // Joined, the second's follow the first's, after its sound's end 0.024 s past its picture's.
    let (all, keys) = frames(&[&one[..], &one].concat());
    let second = (0..25).map(|n| 48_600 + 92_160 + n * 3600);
    assert_eq!(all[25..], second.collect::<Vec<i64>>());
    assert_eq!(keys.len(), 6);
}

#[test]
fn packets_without_data_change_no_frame() {
    let frames = |data: &[u8]| {
        let mut out = Vec::new();
        each_picture(data, &open(data), 0x1E0, &Limits::default(), |p| {
            out.push(p);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        out
    };
    let data = bytes("ps-empty.vob");
    assert_eq!(chunks(&data, &open(&data), 0x1E0).len(), 2001);
    assert!(!frames(&data).is_empty());
    assert_eq!(frames(&data), frames(&data[..4096]));
}
