//! Runs `pieria remux --audio-codec flac` and `alac` on HEVC with 24-bit FLAC that starts 100 ms
//! late, against ffmpeg's copy of the same file with Melete's options
//! (`pieria-remux`'s `tests/files/make.sh`): the same frames of each track in each segment, at the
//! same times, holding the same samples. A copy from a later segment gives the from-start copy's
//! audio byte for byte.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use pieria_core::Limits;

const STARTS: &str = "0,1200000000";

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-remux/tests/files")
        .join(name)
}

/// Runs a copy of the test file with `extra` into a folder of its own, named for `test`.
fn remux(test: &str, extra: &[&str]) -> (Output, PathBuf) {
    remux_file(
        "hevc-flac.mkv",
        test,
        &[&["--starts", STARTS], extra].concat(),
    )
}

fn remux_file(source: &str, test: &str, extra: &[&str]) -> (Output, PathBuf) {
    let name = format!("pieria-remux-lossless-{}-{test}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let source = file(source);
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(["remux".as_ref(), source.as_os_str(), dir.as_os_str()])
        .args(["--video", "0", "--audio", "1"])
        .args(["--offset-ms", "10000"])
        .args(extra)
        .output()
        .unwrap();
    (out, dir)
}

/// The files `names` of a copy with `extra`.
fn copied(test: &str, extra: &[&str], names: &[&str]) -> Vec<Vec<u8>> {
    let (out, dir) = remux(test, extra);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let read = names.iter().map(|n| std::fs::read(dir.join(n)).unwrap());
    let all = read.collect();
    let _ = std::fs::remove_dir_all(&dir);
    all
}

/// A sample's decode time, presentation time and duration, each a fraction over the ticks a
/// second, and its bytes.
type Sample = ([(i128, i128); 3], Vec<u8>);

/// The samples of track `n` (video 0, audio 1) in an init segment and segments joined.
fn samples(segments: &[&[u8]], n: usize) -> Vec<Sample> {
    let whole = segments.concat();
    let limits = Limits::default();
    let movie = pieria_mp4::read(whole.as_slice(), &limits).unwrap();
    let track = &movie.tracks[n];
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
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

/// Whether two samples have the same times in seconds.
fn same_times(a: &Sample, b: &Sample) -> bool {
    a.0.iter().zip(&b.0).all(|(x, y)| x.0 * y.1 == y.0 * x.1)
}

/// The audio of `segments` decoded, and its bit depth.
fn decoded(segments: &[&[u8]]) -> (Vec<i32>, u32) {
    let whole = segments.concat();
    let (mut all, mut depth) = (Vec::new(), 0);
    pieria_audio::each_block(whole.as_slice(), None, &Limits::default(), |audio, _| {
        let block = match audio {
            pieria_audio::Audio::Int(block) => Some(block),
            pieria_audio::Audio::Float(_) => None,
        };
        let block = block.unwrap();
        assert_eq!((block.channels, block.sample_rate), (2, 16_000));
        depth = u32::from(block.bits_per_sample);
        all.extend_from_slice(block.samples);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (all, depth)
}

#[test]
fn converts_the_audio_beside_copied_video_as_ffmpeg_does() {
    let read = |n: &str| std::fs::read(file(&format!("hevc-flac-mkv.{n}"))).unwrap();
    let theirs = [read("init.mp4"), read("0.m4s"), read("1.m4s")];
    let names = ["init.mp4", "seg0.m4s", "seg1.m4s"];
    for codec in ["flac", "alac"] {
        let ours = copied(codec, &["--audio-codec", codec], &names);
        for segment in [1, 2] {
            for track in [0, 1] {
                let a = samples(&[&ours[0], &ours[segment]], track);
                let b = samples(&[&theirs[0], &theirs[segment]], track);
                assert_eq!(
                    a.len(),
                    b.len(),
                    "{codec}, segment {segment}, track {track}"
                );
                for (i, (a, b)) in a.iter().zip(&b).enumerate() {
                    let at = format!("{codec}, segment {segment}, track {track}, sample {i}");
                    assert!(same_times(a, b), "{at}: {:?} against {:?}", a.0, b.0);
                    assert!(track == 1 || a.1 == b.1, "{at}: other bytes");
                }
            }
        }
        let ours = decoded(&[&ours[0], &ours[1], &ours[2]]);
        let theirs = decoded(&[&theirs[0], &theirs[1], &theirs[2]]);
        assert_eq!(ours.1, 24, "{codec}");
        assert_eq!(ours.0.len(), 73_600, "{codec}: 2.3 s of two channels");
        assert!(ours == theirs, "{codec}: other samples");
    }
}

#[test]
fn a_copy_from_a_later_segment_has_the_from_start_copys_audio() {
    for extra in [
        &["--audio-codec", "flac"][..],
        &["--audio-codec", "alac", "--threads", "1"],
        &["--audio-codec", "flac", "--channels", "1"],
    ] {
        let test = format!("full-{}", extra.join(""));
        let full = copied(&test, extra, &["init.mp4", "seg1.m4s"]);
        let later = [extra, &["--from", "1"]].concat();
        let test = format!("later-{}", extra.join(""));
        let later = copied(&test, &later, &["init.mp4", "seg1.m4s"]);
        assert!(full[0] == later[0], "{extra:?}: init segments");
        let audio = |s: &[Vec<u8>]| samples(&[&s[0], &s[1]], 1);
        assert_eq!(audio(&full).len(), 5, "{extra:?}");
        assert!(audio(&full) == audio(&later), "{extra:?}");
    }
}

/// The test file without its audio blocks shown from `from` to `to`, in milliseconds: a file of its
/// own, named for `test`.
fn holed(test: &str, (from, to): (i64, i64)) -> PathBuf {
    let limits = Limits::default();
    let source = std::fs::File::open(file("hevc-flac.mkv")).unwrap();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let contents = pieria_mkv::Contents {
        timestamp_scale: mkv.info.timestamp_scale,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &mkv.tracks,
        chapters: &[],
        tags: &[],
    };
    let path = std::env::temp_dir().join(format!("pieria-holed-{}-{test}.mkv", std::process::id()));
    let out = std::fs::File::create(&path).unwrap();
    let mut writer = pieria_mkv::Writer::new(out, &contents, &limits).unwrap();
    let [video, audio] = [0, 1].map(|n| mkv.tracks[n].number);
    let mut lost = 0;
    pieria_mkv::each_frame(&source, &mkv, &[video, audio], None, &limits, |frame| {
        if frame.track == audio && (from..to).contains(&frame.timestamp) {
            lost += 1;
        } else {
            writer.frame(frame).unwrap();
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert!(lost > 0, "nothing lost");
    writer.finish().unwrap();
    path
}

#[test]
fn sound_after_lost_blocks_stays_at_its_own_time() {
    let names = ["init.mp4", "seg0.m4s", "seg1.m4s"];
    let whole = copied("whole", &["--audio-codec", "flac"], &names);
    let (whole, _) = decoded(&[&whole[0], &whole[1], &whole[2]]);
    let source = holed("gap", (400, 1000));
    let read = |test: &str, extra: &[&str]| {
        let extra = [&["--starts", STARTS, "--audio-codec", "flac"], extra].concat();
        let (out, dir) = remux_file(source.to_str().unwrap(), test, &extra);
        assert!(out.status.success(), "{:?}", out.stderr);
        let files = names.map(|n| std::fs::read(dir.join(n)).unwrap_or_default());
        let _ = std::fs::remove_dir_all(&dir);
        files
    };
    let full = read("gap", &[]);
    let later = read("gap-later", &["--from", "1"]);
    std::fs::remove_file(&source).unwrap();
    let (sound, _) = decoded(&[&full[0], &full[1], &full[2]]);
    assert_eq!(sound.len(), whole.len());
    // Silent for a while, and otherwise the same sound at the same places.
    let other = sound.iter().zip(&whole).filter(|(a, b)| a != b);
    assert!(other.clone().all(|(a, _)| *a == 0));
    assert!(other.count() > 2 * 16_000 / 2, "half a second or more");
    let audio = |s: &[Vec<u8>; 3]| samples(&[&s[0], &s[2]], 1);
    assert!(!audio(&full).is_empty());
    assert!(audio(&full) == audio(&later), "a later copy's audio");
}

#[test]
fn what_it_cant_do_is_refused_before_anything_is_written() {
    for (n, (extra, status)) in [
        // MPEG-TS carries neither.
        (&["--audio-codec", "flac", "--format", "ts"][..], 4),
        // Not made beside copied video, or not of copied audio.
        (&["--audio-codec", "aac"], 2),
        (&["--channels", "2"], 2),
        (&["--audio-codec", "copy", "--levels", "0,0,0"], 2),
        (&["--audio-codec", "flac", "--channels", "3"], 2),
    ]
    .into_iter()
    .enumerate()
    {
        let (out, dir) = remux(&format!("refused-{n}"), extra);
        assert_eq!(out.status.code(), Some(status), "{extra:?}");
        assert!(!dir.exists(), "{extra:?}");
    }
}

#[test]
fn the_track_keeps_its_language() {
    let source = "h264-languages.mp4";
    let language = |test: &str, extra: &[&str]| {
        let extra = [&["--starts", "0", "--format", "fmp4"], extra].concat();
        let (out, dir) = remux_file(source, test, &extra);
        assert!(out.status.success(), "{:?}", out.stderr);
        let init = std::fs::read(dir.join("init.mp4")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let movie = pieria_mp4::read(init.as_slice(), &Limits::default()).unwrap();
        movie.tracks[1].language.clone()
    };
    let copied = language("language-copied", &[]);
    assert_eq!(copied, pieria_mp4::Language::Iso639("deu".to_owned()));
    assert_eq!(language("language", &["--audio-codec", "alac"]), copied);
}
