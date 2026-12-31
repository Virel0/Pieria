//! Reads the video of `pieria-asf`'s test files, made by its `tests/files/make.sh` and `shown.sh`:
//! a decoder is handed what it is from Matroska, and copies keep each frame's times.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use pieria_core::{Error, Limits};
use pieria_remux::{
    Elementary, File, Packet, Role, Tracks, asf_start, clocks, each_packet, each_video_frame,
};

fn asf_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-asf/tests/files")
        .join(name)
}

fn probe_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-probe/tests/files")
        .join(name)
}

/// The units a decoder is handed before the first frame, and each frame's with its time.
type Units = (Vec<Vec<u8>>, Vec<(i64, Vec<Vec<u8>>)>);

/// The first video stream of the file at `path`, as [`Elementary`] gives it.
fn units(path: &Path) -> Units {
    let source = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let stream = &report.streams[0];
    let (asf, mkv);
    let file = if path.extension().unwrap() == "wmv" {
        asf = pieria_asf::read(&source, &limits).unwrap();
        File::Asf(&asf)
    } else {
        mkv = pieria_mkv::read(&source, &limits).unwrap();
        File::Matroska(&mkv)
    };
    let elementary = Elementary::read(&source, &file, stream, &limits).unwrap();
    let mut frames = Vec::new();
    each_video_frame(&source, &file, stream.id, &limits, |f| {
        let units = elementary.units(&f.data)?;
        frames.push((f.pts, units.iter().map(|u| u.to_vec()).collect()));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (
        elementary.config().iter().map(|u| u.to_vec()).collect(),
        frames,
    )
}

#[test]
fn vc1s_decoder_is_handed_the_bytes_it_is_from_matroska() {
    for (asf, mkv) in [
        ("vc1-main.wmv", "vc1-main.mkv"),
        ("vc1-advanced.wmv", "vc1-advanced.mkv"),
        ("shown/vc1-bare.wmv", "vc1-advanced.mkv"),
    ] {
        let (config, frames) = units(&asf_path(asf));
        let (expected_config, expected) = units(&probe_path(mkv));
        assert!(!config.is_empty() && config == expected_config, "{asf}");
        assert_eq!(frames.len(), expected.len(), "{asf}");
        assert!(frames.len() >= 10, "{asf}");
        for (n, (ours, theirs)) in frames.iter().zip(&expected).enumerate() {
            // Without start codes, only a frame's own unit is left.
            let theirs = match asf {
                "shown/vc1-bare.wmv" => theirs.1.last().unwrap().clone(),
                _ => theirs.1.concat(),
            };
            assert!(ours.1.concat() == theirs, "{asf}: frame {n}");
        }
    }
}

/// Every packet of a copy of the video, and the audio if there is any, from the start or from the
/// keyframe shown by `start` milliseconds.
fn copy(name: &str, audio: Option<u64>, start: Option<i64>) -> Vec<Packet> {
    let source = std::fs::File::open(asf_path(name)).unwrap();
    let limits = Limits::default();
    let asf = pieria_asf::read(&source, &limits).unwrap();
    let file = File::Asf(&asf);
    let video = u64::from(asf.streams[0].number);
    let tracks = Tracks {
        video,
        audio,
        reorder_frames: 0,
        frame_rate: (1, 1),
        audio_samples: None,
    };
    assert_eq!(clocks(&file, &tracks).unwrap().0.timescale, 1000);
    let start = start.map(|pts| {
        asf_start(&source, &asf, video, pts, &limits)
            .unwrap()
            .unwrap()
    });
    let mut packets = Vec::new();
    each_packet(&source, &file, &tracks, start, &limits, |p| {
        packets.push(p);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    packets
}

/// The video's packets: when each is shown and decoded, and its size.
fn video(packets: &[Packet]) -> Vec<(i64, i64, usize)> {
    let video = packets.iter().filter(|p| p.role == Role::Video);
    video.map(|p| (p.pts, p.dts, p.data.len())).collect()
}

#[test]
fn copied_h264_and_hevc_come_after_lengths_with_their_times() {
    for name in ["shown/h264.wmv", "shown/h264-silent.wmv", "shown/hevc.wmv"] {
        let packets = copy(name, None, None);
        assert_eq!(packets.len(), 20, "{name}");
        assert!(packets.iter().all(|p| p.pts >= p.dts), "{name}");
        assert!(packets.is_sorted_by_key(|p| p.dts), "{name}");
        for p in &packets {
            let mut rest = &p.data[..];
            while let Some((length, after)) = rest.split_first_chunk::<4>() {
                rest = &after[u32::from_be_bytes(*length) as usize..];
            }
            assert!(rest.is_empty(), "{name}");
        }
    }
}

#[test]
fn a_copy_from_a_later_keyframe_gives_the_same_frames_from_there() {
    let audio = |p: &[Packet]| -> Vec<(i64, Vec<u8>)> {
        let audio = p.iter().filter(|p| p.role == Role::Audio);
        audio.map(|p| (p.pts, p.data.clone())).collect()
    };
    let all = copy("h264-aac.wmv", Some(2), None);
    let keys: Vec<i64> = all
        .iter()
        .filter(|p| p.role == Role::Video && p.keyframe)
        .map(|p| p.pts)
        .collect();
    assert!(keys.len() > 1);
    for key in keys {
        // Any time from the keyframe's to the next's leads to it.
        for ms in [key, key + 1] {
            let later = copy("h264-aac.wmv", Some(2), Some(ms));
            let first = later.iter().find(|p| p.role == Role::Video).unwrap();
            assert!(first.keyframe && first.pts == key, "{ms}");
            let expected: Vec<_> = video(&all)
                .into_iter()
                .skip_while(|f| f.0 != key)
                .filter(|f| f.0 >= key)
                .collect();
            assert_eq!(video(&later), expected, "{ms}");
            // The sound from when it's decoded on, wherever it's stored.
            let wanted: Vec<_> = audio(&all)
                .into_iter()
                .filter(|a| a.0 >= first.dts)
                .collect();
            assert!(audio(&later).ends_with(&wanted), "{ms}");
        }
    }
}

#[test]
fn a_cut_or_damaged_file_never_panics() {
    for name in [
        "h264-aac.wmv",
        "shown/mpeg4-packed.wmv",
        "shown/vc1-bare.wmv",
    ] {
        let whole = std::fs::read(asf_path(name)).unwrap();
        let read = |data: &[u8]| -> Result<usize, Error> {
            let limits = Limits::default();
            let asf = pieria_asf::read(data, &limits)?;
            let file = File::Asf(&asf);
            let id = asf.streams.first().map_or(1, |s| u64::from(s.number));
            let mut frames = 0;
            each_video_frame(data, &file, id, &limits, |_| {
                frames += 1;
                Ok(ControlFlow::Continue(()))
            })?;
            asf_start(data, &asf, id, 500, &limits)?;
            Ok(frames)
        };
        let all = read(&whole).unwrap();
        for cut in (0..whole.len()).step_by(whole.len() / 40) {
            assert!(read(&whole[..cut]).is_ok_and(|n| n <= all) || read(&whole[..cut]).is_err());
        }
        for at in (0..whole.len()).step_by(97) {
            let mut data = whole.clone();
            data[at] ^= 0xFF;
            // Whatever it gives, it ends.
            let _ = read(&data);
        }
    }
}
