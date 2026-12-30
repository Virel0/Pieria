//! Runs `pieria level` on a short trailer (`tests/files/level.mp4`, made by `make.sh`) and reads
//! what it wrote back with Pieria's MP4 reader, audio decoder and loudness meter.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use pieria_core::Limits;

fn trailer() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/level.mp4")
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pieria-level-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("out.mp4")
}

fn level(out: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pieria"))
        .arg("level")
        .arg(trailer())
        .arg(out)
        .args(args)
        .output()
        .unwrap()
}

/// Each video sample's bytes, decode time, composition offset and sync flag.
fn video(path: &Path) -> Vec<(Vec<u8>, u64, i64, bool)> {
    let data = std::fs::read(path).unwrap();
    let movie = pieria_mp4::read(data.as_slice(), &Limits::default()).unwrap();
    let track = movie
        .tracks
        .iter()
        .find(|t| &t.handler.bytes() == b"vide")
        .unwrap();
    let mut out = Vec::new();
    pieria_mp4::each_sample(
        data.as_slice(),
        &movie,
        &[track.id],
        None,
        &Limits::default(),
        |s| {
            let offset = s.sample.presentation_time - s.sample.decode_time as i64;
            out.push((s.data, s.sample.decode_time, offset, s.sample.sync));
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    out
}

/// How many video frames the movie's edit list shows, and how late (in seconds) it starts its
/// sound: what a player shows and when it starts the sound, which the samples alone don't say.
fn shown(path: &Path) -> (usize, f64) {
    let data = std::fs::read(path).unwrap();
    let movie = pieria_mp4::read(data.as_slice(), &Limits::default()).unwrap();
    let kind = |k: &[u8; 4]| {
        movie
            .tracks
            .iter()
            .find(|t| &t.handler.bytes() == k)
            .unwrap()
    };
    let (video, audio) = (kind(b"vide"), kind(b"soun"));
    let in_media = |movie_ticks: u64, track: &pieria_mp4::Track| {
        movie_ticks as f64 / f64::from(movie.timescale) * f64::from(track.timescale)
    };
    let edit = video.edits.iter().find(|e| e.media_time.is_some()).unwrap();
    let (from, length) = (
        edit.media_time.unwrap() as f64,
        in_media(edit.duration, video),
    );
    let frames = pieria_mp4::samples(&video.sample_tables)
        .unwrap()
        .map(Result::unwrap)
        .filter(|s| {
            let at = s.presentation_time as f64 - from;
            at >= 0.0 && at < length - 0.5
        })
        .count();
    let empty: u64 = audio
        .edits
        .iter()
        .take_while(|e| e.media_time.is_none())
        .map(|e| e.duration)
        .sum();
    (frames, empty as f64 / f64::from(movie.timescale))
}

fn loudness(path: &Path) -> pieria_loudness::Loudness {
    let file = std::fs::File::open(path).unwrap();
    pieria_loudness::measure_file(&file, None, &Limits::default())
        .unwrap()
        .unwrap()
        .loudness()
}

#[test]
fn moves_the_sound_by_the_gain_and_copies_the_picture() {
    let out = scratch("gain");
    let done = level(&out, &["--gain", "-6", "--true-peak", "-1"]);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    assert_eq!(video(&out), video(&trailer()));
    // Every one of the 48 frames is shown, though B-frames delay the first by its composition
    // offset.
    assert_eq!(shown(&trailer()).0, 48);
    assert_eq!(shown(&out).0, 48);
    let (before, after) = (loudness(&trailer()), loudness(&out));
    assert_eq!(after.samples, before.samples);
    let moved = after.integrated.unwrap() - before.integrated.unwrap();
    assert!((moved + 6.0).abs() < 0.3, "{moved}");
}

#[test]
fn holds_the_true_peak_under_the_ceiling() {
    let out = scratch("peak");
    let done = level(&out, &["--gain", "12", "--true-peak", "-3"]);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let after = loudness(&out);
    let peak = after.true_peak.unwrap();
    // AAC's coding may lift a limited peak a little: half a decibel at most here.
    assert!(peak <= -2.5, "{peak}");
    assert!(after.integrated.unwrap() > loudness(&trailer()).integrated.unwrap() + 6.0);
}

#[test]
fn refuses_what_it_cant_level() {
    let out = scratch("refused");
    for args in [
        &["--gain", "-6"][..],
        &["--true-peak", "-1"],
        &["--gain", "x", "--true-peak", "-1"],
        &["--gain", "-6", "--true-peak", "1"],
        &["--gain", "-6", "--true-peak", "-1", "--rate", "7000"],
    ] {
        assert_eq!(level(&out, args).status.code(), Some(2), "{args:?}");
    }
    // A file without video to copy.
    let wav = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-audio/tests/files/pcm.wav");
    let done = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .arg("level")
        .arg(wav)
        .arg(&out)
        .args(["--gain", "-6", "--true-peak", "-1"])
        .output()
        .unwrap();
    assert_eq!(done.status.code(), Some(4));
}

#[test]
fn starts_late_sound_as_late() {
    let late = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/level-late.mp4");
    let out = scratch("late");
    let done = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .arg("level")
        .arg(&late)
        .arg(&out)
        .args(["--gain", "-6", "--true-peak", "-1"])
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let (source, levelled) = (shown(&late), shown(&out));
    assert!(source.1 > 0.4, "{source:?}");
    assert!(
        (levelled.1 - source.1).abs() < 0.002,
        "{levelled:?} against {source:?}"
    );
    assert_eq!(levelled.0, 48);
}

#[test]
fn a_trailer_shown_turned_stays_turned() {
    // The first track header, the video's, says to turn the picture by a quarter.
    let turn: [i32; 9] = [0, 0x1_0000, 0, -0x1_0000, 0, 0, 0, 0, 0x4000_0000];
    let mut data = std::fs::read(trailer()).unwrap();
    let at = data.windows(4).position(|w| w == b"tkhd").unwrap() + 4 + 40;
    for (n, value) in turn.iter().enumerate() {
        data[at + 4 * n..at + 4 * n + 4].copy_from_slice(&value.to_be_bytes());
    }
    let out = scratch("turned");
    let source = out.with_file_name("in.mp4");
    std::fs::write(&source, data).unwrap();
    let ran = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .arg("level")
        .args([&source, &out])
        .args(["--gain", "0", "--true-peak", "-1"])
        .output()
        .unwrap();
    assert!(ran.status.success(), "{ran:?}");
    let written = std::fs::read(&out).unwrap();
    let matrices = pieria_mp4::matrices(written.as_slice(), &Limits::default()).unwrap();
    assert_eq!(matrices[0].values, turn);
    assert_eq!(
        matrices[1].values[0], 0x1_0000,
        "the sound's stays as it was"
    );
    std::fs::remove_dir_all(out.parent().unwrap()).unwrap();
}
