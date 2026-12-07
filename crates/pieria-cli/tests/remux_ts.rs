//! Runs `pieria remux` with video into MPEG-TS on files `pieria-remux`'s `tests/files/make.sh`
//! made, every keyframe a start, from the start and from a later keyframe, and checks each
//! segment against the chunk ffmpeg's HLS muxer made of the same file with Melete's copy
//! options, byte for byte; and copies into fMP4 against ffmpeg's, sample by sample.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-remux/tests/files")
        .join(name)
}

/// `ts` without its service description table's packets (packet ID 0x11): DVB's, holding
/// only names, which Pieria doesn't write.
fn without_service_table(ts: &[u8]) -> Vec<u8> {
    ts.chunks(188)
        .filter(|p| u16::from_be_bytes([p[1] & 0x1F, p[2]]) != 0x11)
        .flatten()
        .copied()
        .collect()
}

/// Copies `source` with every keyframe, at `starts` (nanoseconds), starting a segment, from
/// segment `from` on, and compares each segment with ffmpeg's chunks, `NAME.N.ts`, numbered
/// from 0.
fn check(source: &str, name: &str, starts: &str, from: usize) {
    let dir = std::env::temp_dir().join(format!("pieria-remux-ts-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = file(source);
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(["remux".as_ref(), path.as_os_str(), dir.as_os_str()])
        .args(["--video", "0", "--audio", "1", "--starts", starts])
        .args(["--from", &from.to_string()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{name}: {:?}", out.stderr);
    let theirs: Vec<Vec<u8>> = (0..)
        .map_while(|n| std::fs::read(file(&format!("{name}.{n}.ts"))).ok())
        .collect();
    assert_eq!(
        theirs.len() + from,
        starts.split(',').count(),
        "{name}: ffmpeg's chunks"
    );
    for (n, theirs) in theirs.iter().enumerate() {
        let ours = std::fs::read(dir.join(format!("seg{}.ts", n + from))).unwrap();
        assert!(ours == without_service_table(theirs), "{name}, chunk {n}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn steps_the_first_decode_times_as_ffmpeg_does() {
    // H.264 at 12 fps with B-frames in Matroska: the two frames decoded before the first are
    // given -167 and -84 ms, a frame of 83.33 ms stepped by its 83 whole milliseconds.
    check("h264-bframes.mkv", "h264-bframes-mkv", "0,2000000000", 0);
}

#[test]
fn puts_audio_before_the_first_keyframe_in_its_chunk_as_ffmpeg_does() {
    // H.264 decoded from 0 with AAC from -21 ms: ffmpeg's first chunk holds that audio, after
    // the keyframe, rather than a chunk of its own before it.
    check(
        "h264-lead.mkv",
        "h264-lead-mkv",
        "0,1000000000,2000000000",
        0,
    );
}

#[test]
fn counts_audio_in_samples_as_ffmpeg_does() {
    // AAC at 44.1 kHz in Matroska, stored in milliseconds: ffmpeg counts samples from the first
    // frame, and in its copy from a later keyframe, from the first frame after that keyframe.
    let starts = "0,1000000000,2000000000";
    check("h264-aac.mkv", "h264-aac-mkv", starts, 0);
    check("h264-aac.mkv", "h264-aac-mkv-from1", starts, 1);
}

#[test]
fn places_laced_audio_as_ffmpeg_does() {
    // E-AC-3, whose stored times ffmpeg keeps, laced four frames to a block.
    check(
        "video-laced.mkv",
        "video-laced-mkv",
        "0,1000000000,2000000000",
        0,
    );
}

#[test]
fn expects_the_first_audio_frame_at_zero_as_ffmpeg_does() {
    // AAC stored first at 1 ms: ffmpeg's count expects it at 0 and writes it at 0.5 ms.
    check(
        "h264-near-zero.mkv",
        "h264-near-zero-mkv",
        "0,1000000000,2000000000",
        0,
    );
}

#[test]
fn writes_und_for_an_mp4_track_that_says_so() {
    // The audio track's language is `und`: ffmpeg's program map carries it.
    check("h264-bframes.mp4", "h264-bframes-mp4", "0,2000000000", 0);
}

/// Copies `source` from segment `from`, every keyframe in `starts` a start, and gives each
/// segment written, by number.
fn segments(source: &str, starts: &str, from: usize) -> Vec<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!(
        "pieria-remux-ts-{}-{source}-{from}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let path = file(source);
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(["remux".as_ref(), path.as_os_str(), dir.as_os_str()])
        .args(["--video", "0", "--audio", "1", "--starts", starts])
        .args(["--from", &from.to_string()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{source}: {:?}", out.stderr);
    let all = (0..starts.split(',').count())
        .map(|n| std::fs::read(dir.join(format!("seg{n}.ts"))).unwrap_or_default())
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    all
}

/// The audio's bytes (packet ID 0x101) in a segment, its PES headers left out: its frames.
fn audio_frames(ts: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in ts.chunks(188) {
        if u16::from_be_bytes([p[1] & 0x1F, p[2]]) != 0x101 {
            continue;
        }
        let mut at = 4;
        if p[3] & 0x20 != 0 {
            at += 1 + usize::from(p[4]);
        }
        if p[1] & 0x40 != 0 {
            at += 9 + usize::from(p[at + 8]);
        }
        out.extend_from_slice(&p[at..]);
    }
    out
}

/// The presentation time of a segment's first audio PES packet, in 90 kHz ticks.
fn first_audio_time(ts: &[u8]) -> u64 {
    let p = ts
        .chunks(188)
        .find(|p| u16::from_be_bytes([p[1] & 0x1F, p[2]]) == 0x101 && p[1] & 0x40 != 0)
        .unwrap();
    let at = 4 + if p[3] & 0x20 != 0 {
        1 + usize::from(p[4])
    } else {
        0
    };
    let t = &p[at + 9..at + 14];
    (u64::from(t[0] >> 1) & 7) << 30
        | u64::from(t[1]) << 22
        | u64::from(t[2] >> 1) << 15
        | u64::from(t[3]) << 7
        | u64::from(t[4] >> 1)
}

#[test]
fn a_restart_puts_every_audio_frame_where_the_copy_from_the_start_does() {
    // The frame stored at the 2 s keyframe's time, counted a fraction of a millisecond before
    // it: segments are chosen by stored times, so both copies put it after the keyframe, once.
    // ffmpeg's copy from the start puts it before, and its restart after, which repeats it.
    let starts = "0,1000000000,2000000000";
    let whole = segments("h264-seam.mkv", starts, 0);
    let restarted = segments("h264-seam.mkv", starts, 2);
    assert_eq!(audio_frames(&restarted[2]), audio_frames(&whole[2]));
    // The restart is ffmpeg's own, byte for byte.
    check("h264-seam.mkv", "h264-seam-mkv-from2", starts, 2);
}

#[test]
fn a_restart_keeps_audio_stored_before_its_keyframe_at_its_stored_time() {
    // Three AAC frames stored before the 1 s keyframe in its cluster, decoded after it (929,
    // 952 and 975 ms): ffmpeg's restart skips them, leaving a gap; Pieria's keeps them, as the
    // copy from the start does, at their stored times, and counts from the frame after the
    // keyframe as ffmpeg does, so the next chunk equals ffmpeg's but for continuity counters.
    let starts = "0,1000000000,2000000000";
    let whole = segments("h264-aac-pre.mkv", starts, 0);
    let restarted = segments("h264-aac-pre.mkv", starts, 1);
    assert_eq!(audio_frames(&restarted[1]), audio_frames(&whole[1]));
    assert_eq!(first_audio_time(&restarted[1]), 126_000 + 929 * 90);
    let counters_cleared = |ts: &[u8]| -> Vec<u8> {
        ts.chunks(188)
            .filter(|p| u16::from_be_bytes([p[1] & 0x1F, p[2]]) != 0x11)
            .flat_map(|p| {
                let mut p = p.to_vec();
                p[3] &= 0xF0;
                p
            })
            .collect()
    };
    let ffmpeg = std::fs::read(file("h264-aac-pre-mkv-from1.1.ts")).unwrap();
    assert!(counters_cleared(&restarted[2]) == counters_cleared(&ffmpeg));
    let ffmpeg_first = std::fs::read(file("h264-aac-pre-mkv-from1.0.ts")).unwrap();
    assert!(audio_frames(&ffmpeg_first).len() < audio_frames(&restarted[1]).len());
}

/// A sample's track, decode time, presentation time and duration in seconds (each a fraction
/// over the track's ticks a second), and its size.
type Sample = (u32, [(i128, i128); 3], u32);

/// Every sample of an fMP4 copy, init segment then fragments joined.
fn fmp4_samples(whole: &[u8]) -> Vec<Sample> {
    let limits = pieria_core::Limits::default();
    let movie = pieria_mp4::read(whole, &limits).unwrap();
    let ids: Vec<u32> = movie.tracks.iter().map(|t| t.id).collect();
    let mut out = Vec::new();
    pieria_mp4::each_sample(whole, &movie, &ids, None, &limits, |s| {
        let scale = i128::from(
            movie
                .tracks
                .iter()
                .find(|t| t.id == s.track)
                .unwrap()
                .timescale,
        );
        let t = |v: i128| (v, scale);
        let decode = i128::from(s.sample.decode_time);
        out.push((
            s.track,
            [
                t(decode),
                t(i128::from(s.sample.presentation_time)),
                t(i128::from(s.duration)),
            ],
            u32::try_from(s.data.len()).unwrap(),
        ));
        Ok(std::ops::ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn times_fmp4_samples_as_ffmpeg_does() {
    // HEVC with AAC at 44.1 kHz: from Matroska, ffmpeg counts the audio in samples and starts
    // each fragment where the last one ended, the last sample of each lasting as the file says;
    // from MP4, whose times jitter by a sample, it keeps the stored times. Every sample's
    // times, duration and size match, in seconds: ffmpeg's video ticks are 1/16,000 s, Pieria's
    // 1/90,000 s for Matroska.
    for (source, name) in [
        ("hevc-aac.mkv", "hevc-aac-mkv"),
        ("hevc-aac.mp4", "hevc-aac-mp4"),
    ] {
        let dir =
            std::env::temp_dir().join(format!("pieria-remux-ts-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = file(source);
        let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
            .args(["remux".as_ref(), path.as_os_str(), dir.as_os_str()])
            .args(["--video", "0", "--audio", "1", "--offset-ms", "10000"])
            .args(["--starts", "0,1000000000,2000000000"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{name}: {:?}", out.stderr);
        let mut ours = std::fs::read(dir.join("init.mp4")).unwrap();
        let mut theirs = std::fs::read(file(&format!("{name}.init.mp4"))).unwrap();
        for n in 0..3 {
            ours.extend(std::fs::read(dir.join(format!("seg{n}.m4s"))).unwrap());
            theirs.extend(std::fs::read(file(&format!("{name}.{n}.m4s"))).unwrap());
        }
        let (ours, theirs) = (fmp4_samples(&ours), fmp4_samples(&theirs));
        assert_eq!(ours.len(), theirs.len(), "{name}");
        for (i, (a, b)) in ours.iter().zip(&theirs).enumerate() {
            let same = a.0 == b.0
                && a.2 == b.2
                && a.1.iter().zip(&b.1).all(|(x, y)| x.0 * y.1 == y.0 * x.1);
            assert!(same, "{name}, sample {i}: {a:?} against ffmpeg's {b:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
