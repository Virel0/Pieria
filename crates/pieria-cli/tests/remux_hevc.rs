//! Runs `pieria keyframes` and `pieria remux` on HEVC that `pieria-remux`'s `tests/files/make.sh`
//! put in AVI, which stores no presentation times, and in Matroska, which does: the same frames,
//! in open groups of pictures, each keyframe holding its parameter sets. The copies of both are
//! checked against ffmpeg's copies of the Matroska file with Melete's options: MPEG-TS byte for
//! byte, fMP4 sample by sample, and the configuration record Pieria writes from the AVI file's
//! parameter sets against ffmpeg's, read back with Pieria's own MP4 reader.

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

/// The keyframes `pieria keyframes` lists for `source`, joined for `--starts`.
fn starts(source: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(["keyframes".as_ref(), file(source).as_os_str()])
        .output()
        .unwrap();
    assert!(out.status.success());
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let times: Vec<String> = list["keyframes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["pts_ns"].to_string())
        .collect();
    times.join(",")
}

/// The segments of a copy of `source`'s video into `format`, the init segment first for fMP4,
/// at the keyframes `pieria keyframes` lists. fMP4's times are moved by 10 s, as Melete moves
/// them and ffmpeg's copies were; MPEG-TS's writer moves them by 1.4 s itself, as ffmpeg does.
fn copy(source: &str, format: &str) -> Vec<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!(
        "pieria-remux-hevc-{}-{source}-{format}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let starts = starts(source);
    assert_eq!(
        starts, "0,1200000000",
        "{source}: keyframes at frames 0 and 30"
    );
    let offset = if format == "ts" { "0" } else { "10000" };
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(["remux".as_ref(), file(source).as_os_str(), dir.as_os_str()])
        .args(["--video", "0", "--starts", &starts, "--format", format])
        .args(["--offset-ms", offset])
        .output()
        .unwrap();
    assert!(out.status.success(), "{source}: {:?}", out.stderr);
    let names = match format {
        "ts" => vec!["seg0.ts", "seg1.ts"],
        _ => vec!["init.mp4", "seg0.m4s", "seg1.m4s"],
    };
    let all = names
        .iter()
        .map(|n| std::fs::read(dir.join(n)).unwrap())
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    all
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

#[test]
fn copies_hevc_into_mpeg_ts_as_ffmpeg_does() {
    // ffmpeg can't copy the AVI file into MPEG-TS, for want of presentation times: its chunks of
    // the Matroska file are the reference, for both.
    let ffmpeg: Vec<Vec<u8>> = (0..2)
        .map(|n| std::fs::read(file(&format!("hevc-copy-mkv.{n}.ts"))).unwrap())
        .collect();
    for source in ["hevc-copy.avi", "hevc-copy.mkv"] {
        let ours = copy(source, "ts");
        for (n, (ours, theirs)) in ours.iter().zip(&ffmpeg).enumerate() {
            assert!(
                *ours == without_service_table(theirs),
                "{source}, chunk {n}"
            );
        }
    }
}

/// Every sample of an fMP4 copy (its segments joined): its decode time, presentation time and
/// duration in seconds, each a fraction over the track's ticks a second, and its bytes; and the
/// track's `hvcC` record.
type Samples = (Vec<([(i128, i128); 3], Vec<u8>)>, Vec<u8>);

fn fmp4_samples(segments: &[Vec<u8>]) -> Samples {
    let whole = segments.concat();
    let limits = pieria_core::Limits::default();
    let movie = pieria_mp4::read(whole.as_slice(), &limits).unwrap();
    let track = &movie.tracks[0];
    let record = track.entries[0].atom(b"hvcC").unwrap().to_vec();
    let scale = i128::from(track.timescale);
    let mut out = Vec::new();
    pieria_mp4::each_sample(whole.as_slice(), &movie, &[track.id], None, &limits, |s| {
        let t = |v: i128| (v, scale);
        let times = [
            t(i128::from(s.sample.decode_time)),
            t(i128::from(s.sample.presentation_time)),
            t(i128::from(s.duration)),
        ];
        out.push((times, s.data));
        Ok(std::ops::ControlFlow::Continue(()))
    })
    .unwrap();
    (out, record)
}

#[test]
fn copies_hevc_into_fmp4_as_ffmpeg_does() {
    let ffmpeg: Vec<Vec<u8>> = ["init.mp4", "0.m4s", "1.m4s"]
        .iter()
        .map(|n| std::fs::read(file(&format!("hevc-copy-mkv.{n}"))).unwrap())
        .collect();
    let (theirs, their_record) = fmp4_samples(&ffmpeg);
    assert_eq!(theirs.len(), 60);
    for source in ["hevc-copy.avi", "hevc-copy.mkv"] {
        let (ours, record) = fmp4_samples(&copy(source, "fmp4"));
        // Written from the AVI file's parameter sets, the record is ffmpeg's, byte for byte.
        // Matroska's is copied as the file has it, its arrays not marked complete.
        if source.ends_with(".avi") {
            assert_eq!(record, their_record);
        }
        assert_eq!(ours.len(), theirs.len(), "{source}");
        for (i, (a, b)) in ours.iter().zip(&theirs).enumerate() {
            // The same times in seconds: Pieria's ticks are 1/90,000 s, ffmpeg's 1/12,800 s.
            let same = a.0.iter().zip(&b.0).all(|(x, y)| x.0 * y.1 == y.0 * x.1);
            assert!(
                same && a.1 == b.1,
                "{source}, sample {i}: {:?} against {:?}",
                a.0,
                b.0
            );
        }
    }
}
