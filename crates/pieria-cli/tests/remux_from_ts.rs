//! Runs `pieria remux` on transport streams `pieria-remux`'s `tests/files/make.sh` made, H.264
//! with AAC and HEVC with AC-3 in a file with arrival times, every keyframe a start: the segments
//! against ffmpeg's copies of the same files, a later run against the full one, the sound made
//! anew, a clock that starts again, and damage.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

use pieria_core::Limits;

const STARTS: &str = "1566666666,2566666666,3566666666,4566666666";
const H264: &str = "from-ts-h264.ts";
const HEVC: &str = "from-ts-hevc.m2ts";

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-remux/tests/files")
        .join(name)
}

/// What a copy left in its folder: its init segment, if any, and segments 0 to 3, empty where not
/// written; or none where it made no folder.
struct Copied {
    out: Output,
    init: Vec<u8>,
    segments: Option<Vec<Vec<u8>>>,
}

/// Copies the file at `source` with `extra` options.
fn remux(source: &Path, extra: &[&str]) -> Copied {
    static RUNS: AtomicU32 = AtomicU32::new(0);
    let run = RUNS.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("pieria-from-ts-{}-{run}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(["remux".as_ref(), source.as_os_str(), dir.as_os_str()])
        .args(["--video", "0", "--audio", "1", "--starts", STARTS])
        .args(extra)
        .output()
        .unwrap();
    let extension = if extra.contains(&"fmp4") { "m4s" } else { "ts" };
    let read = |name: String| std::fs::read(dir.join(name)).unwrap_or_default();
    let copied = Copied {
        out,
        init: read("init.mp4".into()),
        segments: dir.exists().then(|| {
            (0..4)
                .map(|n| read(format!("seg{n}.{extension}")))
                .collect()
        }),
    };
    let _ = std::fs::remove_dir_all(&dir);
    copied
}

/// [`remux`] of a file that's copied whole: its init segment and segments.
fn copied(source: &Path, extra: &[&str]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let copied = remux(source, extra);
    let said = String::from_utf8_lossy(&copied.out.stderr);
    assert!(
        copied.out.status.success(),
        "{} {extra:?}: {said}",
        source.display()
    );
    (copied.init, copied.segments.unwrap())
}

/// `ts` without its service description table's packets (packet ID 0x11), which Pieria doesn't
/// write.
fn without_service_table(ts: &[u8]) -> Vec<u8> {
    ts.chunks(188)
        .filter(|p| u16::from_be_bytes([p[1] & 0x1F, p[2]]) != 0x11)
        .flatten()
        .copied()
        .collect()
}

/// `ts` with every packet's continuity counter 0: a later run counts from its own start.
fn without_counters(ts: &[u8]) -> Vec<u8> {
    let mut ts = ts.to_vec();
    ts.chunks_mut(188).for_each(|p| p[3] &= 0xF0);
    ts
}

/// A frame: its track, when it's decoded and shown, in seconds as fractions, and its bytes.
type Sample = (u32, [(i128, i128); 2], Vec<u8>);

/// The samples of a segment behind its init segment.
fn samples(init: &[u8], segment: &[u8]) -> Vec<Sample> {
    let whole = [init, segment].concat();
    let limits = Limits::default();
    let movie = pieria_mp4::read(whole.as_slice(), &limits).unwrap();
    let ids: Vec<u32> = movie.tracks.iter().map(|t| t.id).collect();
    let mut out = Vec::new();
    pieria_mp4::each_sample(whole.as_slice(), &movie, &ids, None, &limits, |s| {
        let track = movie.tracks.iter().find(|t| t.id == s.track).unwrap();
        let scale = i128::from(track.timescale);
        let times = [
            (i128::from(s.sample.decode_time), scale),
            (i128::from(s.sample.presentation_time), scale),
        ];
        out.push((s.track, times, s.data));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn copies_into_mpeg_ts_as_ffmpeg_does() {
    for source in [H264, HEVC] {
        let (_, ours) = copied(&file(source), &["--format", "ts"]);
        let name = source.split('.').next().unwrap();
        for (n, ours) in ours.iter().enumerate() {
            let theirs = std::fs::read(file(&format!("{name}.{n}.ts"))).unwrap();
            assert!(*ours == without_service_table(&theirs), "{source}, {n}");
        }
    }
}

#[test]
fn copies_into_fmp4_as_ffmpeg_does() {
    for source in [H264, HEVC] {
        let (init, ours) = copied(&file(source), &["--format", "fmp4"]);
        let name = source.split('.').next().unwrap();
        let theirs = |n: &str| std::fs::read(file(&format!("{name}.{n}"))).unwrap();
        for (n, ours) in ours.iter().enumerate() {
            let ours = samples(&init, ours);
            let theirs = samples(&theirs("init.mp4"), &theirs(&format!("{n}.m4s")));
            assert_eq!(ours.len(), theirs.len(), "{source}, {n}");
            for (a, b) in ours.iter().zip(&theirs) {
                let same = |(x, y): (&(i128, i128), &(i128, i128))| x.0 * y.1 == y.0 * x.1;
                assert!(
                    a.1.iter().zip(&b.1).all(same),
                    "{source}, {n}: times {:?} {:?}",
                    (a.0, a.1),
                    (b.0, b.1)
                );
                assert!((a.0, &a.2) == (b.0, &b.2), "{source}, {n}: bytes");
            }
        }
    }
}

#[test]
fn a_later_run_has_the_full_runs_segments() {
    for source in [H264, HEVC] {
        let (_, full) = copied(&file(source), &["--format", "ts"]);
        let (init, full_mp4) = copied(&file(source), &["--format", "fmp4"]);
        for from in 1..4 {
            let from_arg = from.to_string();
            let (_, later) = copied(&file(source), &["--format", "ts", "--from", &from_arg]);
            let (later_init, later_mp4) =
                copied(&file(source), &["--format", "fmp4", "--from", &from_arg]);
            assert!(init == later_init, "{source}");
            for n in 0..4 {
                let what = format!("{source}, {n} from {from}");
                assert_eq!(later[n].is_empty(), n < from, "{what}");
                if n >= from {
                    let (a, b) = (&full[n], &later[n]);
                    assert!(without_counters(a) == without_counters(b), "{what}");
                    let (a, b) = (&full_mp4[n], &later_mp4[n]);
                    assert!(samples(&init, a) == samples(&init, b), "{what}, fMP4");
                }
            }
        }
    }
}

#[test]
fn makes_the_sound_anew() {
    let aac = ["--audio-codec", "aac", "--offset-ms", "10000", "--format"];
    for source in [H264, HEVC] {
        let copy = ["--offset-ms", "10000", "--format", "fmp4"];
        let (copy_init, copy) = copied(&file(source), &copy);
        let (init, full) = copied(&file(source), &[&aac[..], &["fmp4"]].concat());
        let later = [&aac[..], &["fmp4", "--from", "2"]].concat();
        let (_, later) = copied(&file(source), &later);
        let times = |all: &[Sample], track: u32| -> Vec<_> {
            let of = all.iter().filter(|s| s.0 == track);
            of.map(|s| s.1).collect()
        };
        let mut heard = 0;
        for n in 0..4 {
            let made = samples(&init, &full[n]);
            let pictures = |all: &[Sample]| -> Vec<Sample> {
                all.iter().filter(|s| s.0 == 1).cloned().collect()
            };
            assert!(pictures(&made) == pictures(&samples(&copy_init, &copy[n])));
            heard += times(&made, 2).len();
            if n >= 2 {
                let later = samples(&init, &later[n]);
                assert!(pictures(&made) == pictures(&later), "{source}, {n}");
                assert_eq!(times(&made, 2), times(&later, 2), "{source}, {n}");
            }
        }
        // 4 s at 48 kHz are 187.5 frames, and the encoder starts one early.
        assert!((188..=191).contains(&heard), "{source}: {heard}");
        let (_, ts) = copied(&file(source), &[&aac[..], &["ts"]].concat());
        assert!(ts.iter().all(|s| !s.is_empty()), "{source}");
    }
}

/// `data` in a file of its own while `then` runs on it.
fn with_file<T>(name: &str, data: &[u8], then: impl FnOnce(&Path) -> T) -> T {
    let path = std::env::temp_dir().join(format!("pieria-from-ts-{}-{name}", std::process::id()));
    std::fs::write(&path, data).unwrap();
    let out = then(&path);
    let _ = std::fs::remove_file(&path);
    out
}

#[test]
fn a_clock_that_starts_again_is_refused_before_anything_is_written() {
    let one = std::fs::read(file(H264)).unwrap();
    with_file("joined.ts", &[&one[..], &one].concat(), |path| {
        for extra in [&["--from", "0"], &["--from", "2"]] {
            let refused = remux(path, extra);
            assert_eq!(refused.out.status.code(), Some(4), "{extra:?}");
            assert!(refused.segments.is_none(), "{extra:?}");
        }
    });
}

#[test]
fn damage_loses_only_what_it_hits() {
    // Three packets overwritten in the third second, sync bytes and all: of the sound, within a PES
    // packet that holds 17 frames.
    let mut data = std::fs::read(file(H264)).unwrap();
    let at = 125 * 188;
    assert_eq!(data[at + 1..at + 3], [0x01, 0x01], "the sound's packet ID");
    data[at + 100..at + 100 + 3 * 188].fill(0xAA);
    let (_, whole) = copied(&file(H264), &["--format", "ts"]);
    let (init, whole_mp4) = copied(&file(H264), &["--format", "fmp4"]);
    with_file("damaged.ts", &data, |path| {
        let (_, ours) = copied(path, &["--format", "ts"]);
        assert!(ours[..2] == whole[..2]);
        assert!(ours[2] != whole[2]);
        assert!(without_counters(&ours[3]) == without_counters(&whole[3]));
        let (_, ours) = copied(path, &["--format", "fmp4"]);
        let (ours, whole) = (samples(&init, &ours[2]), samples(&init, &whole_mp4[2]));
        // The sound after what's lost keeps its count until a packet states a time.
        let held = |s: &Sample| whole.iter().any(|w| (w.0, &w.2) == (s.0, &s.2));
        let kept = ours.iter().filter(|s| held(s)).count();
        assert!((49..59).contains(&kept), "{kept}");
        // And one frame joined from what's left of two, which only its decoder can tell.
        assert_eq!((ours.len(), whole.len()), (kept + 1, 59));
    });
}

#[test]
fn what_it_cant_copy_is_refused_before_anything_is_written() {
    // The sound alone.
    let dir = std::env::temp_dir().join(format!("pieria-from-ts-{}-alone", std::process::id()));
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(["remux".as_ref(), file(H264).as_os_str(), dir.as_os_str()])
        .args(["--audio", "1", "--starts", STARTS])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4));
    assert!(!dir.exists());
    // A start no keyframe is shown at.
    let wrong = "1566666666,2600000000";
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(["remux".as_ref(), file(H264).as_os_str(), dir.as_os_str()])
        .args(["--video", "0", "--starts", wrong, "--from", "1"])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(5));
}
