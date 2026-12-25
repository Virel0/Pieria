//! Runs `pieria remux --audio-codec aac` on HEVC with FLAC that starts 100 ms late, into fMP4 and
//! MPEG-TS, against ffmpeg's copy of the same file with Melete's options (`pieria-remux`'s
//! `tests/files/make.sh`): the same pictures and as many AAC frames in each segment, at the same
//! times.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use pieria_core::Limits;

const FMP4: [&str; 3] = ["init.mp4", "seg0.m4s", "seg1.m4s"];
const TS: [&str; 2] = ["seg0.ts", "seg1.ts"];

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-remux/tests/files")
        .join(name)
}

/// Runs a copy with `extra` into a folder of its own, named for `test`.
fn remux(test: &str, extra: &[&str]) -> (Output, PathBuf) {
    let extra = [&["--starts", "0,1200000000"], extra].concat();
    remux_file("hevc-flac.mkv", test, &extra)
}

fn remux_file(source: &str, test: &str, extra: &[&str]) -> (Output, PathBuf) {
    let name = format!("pieria-remux-aac-{}-{test}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(["remux".as_ref(), file(source).as_os_str(), dir.as_os_str()])
        .args(["--video", "0", "--audio", "1"])
        .args(extra)
        .output()
        .unwrap();
    (out, dir)
}

/// The files `names` of a copy with AAC, its times 10 s on, and `extra`; empty where it wrote none.
fn copied(test: &str, extra: &[&str], names: &[&str]) -> Vec<Vec<u8>> {
    let extra = [&["--audio-codec", "aac", "--offset-ms", "10000"], extra].concat();
    let (out, dir) = remux(test, &extra);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{test}: {said}");
    let read = |n: &&str| std::fs::read(dir.join(n)).unwrap_or_default();
    let all = names.iter().map(read).collect();
    let _ = std::fs::remove_dir_all(&dir);
    all
}

/// A frame: when it's decoded and shown, in the track's ticks, and its bytes.
type Frame = (i64, i64, Vec<u8>);

/// The frames of track `n` (video 0, audio 1) of a segment behind its init segment.
fn in_fmp4(init: &[u8], segment: &[u8], n: usize) -> Vec<Frame> {
    let whole = [init, segment].concat();
    let limits = Limits::default();
    let movie = pieria_mp4::read(whole.as_slice(), &limits).unwrap();
    let track = &movie.tracks[n];
    let ticks = |t: i64| t * 90_000 / i64::from(track.timescale);
    let mut out = Vec::new();
    pieria_mp4::each_sample(whole.as_slice(), &movie, &[track.id], None, &limits, |s| {
        let decoded = ticks(s.sample.decode_time as i64);
        out.push((decoded, ticks(s.sample.presentation_time), s.data));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

/// The same of a transport stream, whose AAC frames come several to a packet behind headers.
fn in_ts(segment: &[u8], n: usize) -> Vec<Frame> {
    // 1,024 samples at 16 kHz.
    in_ts_of(segment, n, 5760)
}

/// The same where an audio frame lasts `frame` ticks.
fn in_ts_of(segment: &[u8], n: usize, frame: i64) -> Vec<Frame> {
    let limits = Limits::default();
    let ts = pieria_ts::read(segment, &limits).unwrap();
    let mut out = Vec::new();
    pieria_ts::each_payload(segment, &ts, 0x100 + n as u16, &limits, |p| {
        let shown = p.pts.unwrap() as i64;
        let decoded = p.dts.map_or(shown, |t| t as i64);
        if n == 0 {
            out.push((decoded, shown, p.data.to_vec()));
            return Ok(ControlFlow::Continue(()));
        }
        let mut rest = &p.data[..];
        for k in 0.. {
            let Some(h) = rest.get(..7) else { break };
            assert_eq!((h[0], h[1] & 0xF6), (0xFF, 0xF0), "an ADTS header");
            let len = usize::from(h[3] & 3) << 11 | usize::from(h[4]) << 3 | usize::from(h[5] >> 5);
            let at = shown + k * frame;
            out.push((at, at, rest[7..len].to_vec()));
            rest = &rest[len..];
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

fn times(frames: &[Frame]) -> Vec<(i64, i64)> {
    frames.iter().map(|f| (f.0, f.1)).collect()
}

#[test]
fn makes_aac_beside_copied_video_where_ffmpeg_does() {
    let theirs = |n: &str| std::fs::read(file(&format!("hevc-aac-made.{n}"))).unwrap();
    let fmp4 = copied("fmp4", &[], &FMP4);
    let ts = copied("ts", &["--format", "ts"], &TS);
    let mut heard = 0;
    for n in 0..2 {
        for track in [0, 1] {
            let ours = in_fmp4(&fmp4[0], &fmp4[n + 1], track);
            let want = in_fmp4(&theirs("init.mp4"), &theirs(&format!("{n}.m4s")), track);
            assert_eq!(times(&ours), times(&want), "fMP4 {n}, track {track}");
            assert!(track == 1 || ours == want, "fMP4 {n}: other pictures");
            let ours = in_ts(&ts[n], track);
            let want = in_ts(&theirs(&format!("{n}.ts")), track);
            assert_eq!(times(&ours), times(&want), "MPEG-TS {n}, track {track}");
            assert!(track == 1 || ours == want, "MPEG-TS {n}: other pictures");
            heard += ours.len() * track;
        }
    }
    // 2.3 s at 16 kHz, a frame before it and the last one filled up.
    assert_eq!(heard, 37);
}

#[test]
fn the_sound_is_the_sources() {
    let ts = copied("sound", &["--format", "ts"], &TS).concat();
    // One channel after the other within a block.
    let decode = |data: &[u8]| {
        let mut left: Vec<f32> = Vec::new();
        pieria_audio::each_block(data, None, &Limits::default(), |audio, _| {
            match audio {
                pieria_audio::Audio::Float(b) => left.extend_from_slice(&b.samples[..b.len]),
                pieria_audio::Audio::Int(b) => {
                    let full = (1_u32 << (b.bits_per_sample - 1)) as f32;
                    left.extend(b.samples[..b.len].iter().map(|&s| s as f32 / full));
                }
            }
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        left
    };
    let source = decode(&std::fs::read(file("hevc-flac.mkv")).unwrap());
    assert_eq!(source.len(), 36_800, "2.3 s");
    // AAC's first frame comes before the sound.
    let ours = &decode(&ts)[1024..][..source.len()];
    let power = |s: &mut dyn Iterator<Item = f32>| s.map(|v| f64::from(v * v)).sum::<f64>();
    let error = power(&mut source.iter().zip(ours).map(|(a, b)| a - b));
    let signal = power(&mut source.iter().copied());
    assert!(signal > 1e6 * error, "{signal} against {error}");
}

#[test]
fn a_copy_from_a_later_segment_has_the_from_start_copys_audio() {
    for (format, names) in [("fmp4", &FMP4[..]), ("ts", &TS[..])] {
        let full = copied(&format!("full-{format}"), &["--format", format], names);
        let from = ["--format", format, "--from", "1"];
        let later = copied(&format!("later-{format}"), &from, names);
        let sound = |files: &[Vec<u8>]| match files {
            [init, _, last] => in_fmp4(init, last, 1),
            [_, last] => in_ts(last, 1),
            _ => Vec::new(),
        };
        assert!(sound(&full).len() > 15, "{format}");
        assert!(sound(&full) == sound(&later), "{format}");
    }
}

/// The copy from the file's start encodes 564 frames before the second segment (one before the
/// sound, then 562.5 frames' worth), the later one the last 512 to 528 of those. Both then have the same state, which `transcode`'s measurements found
/// after most starts, not all.
#[test]
fn a_later_copy_has_the_same_audio_after_a_run_in_shorter_than_what_comes_before() {
    let sound = |test: &str, from: &[&str]| {
        let always = ["--starts", "0,12000000000", "--format", "ts"];
        let aac = ["--audio-codec", "aac", "--offset-ms", "10000"];
        let extra = [&always[..], &aac, from].concat();
        let (out, dir) = remux_file("hevc-flac-long.mkv", test, &extra);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{test}: {said}");
        let read = |n: &str| std::fs::read(dir.join(n)).unwrap_or_default();
        let files = TS.map(read);
        let _ = std::fs::remove_dir_all(&dir);
        files
    };
    let full = sound("long-full", &[]);
    let later = sound("long-later", &["--from", "1"]);
    assert!(later[0].is_empty());
    let frames = |data: &[u8]| in_ts_of(data, 1, 1920);
    assert_eq!(frames(&full[0]).len(), 564);
    let (full, later) = (frames(&full[1]), frames(&later[1]));
    assert!(full.len() > 90 && times(&full) == times(&later));
    assert!(full == later, "other bytes");
}

#[test]
fn takes_the_bit_rate_and_channels_asked_for() {
    let size = |test: &str, extra: &[&str]| {
        let files = copied(test, extra, &FMP4);
        let movie = pieria_mp4::read(files[0].as_slice(), &Limits::default()).unwrap();
        let sound = in_fmp4(&files[0], &files[1], 1);
        let channels = match movie.tracks[1].entries[0].kind {
            pieria_mp4::EntryKind::Audio { channels, .. } => channels,
            _ => 0,
        };
        (sound.iter().map(|f| f.2.len()).sum::<usize>(), channels)
    };
    let (most, stereo) = size("rate-most", &[]);
    let (least, mono) = size("rate-32", &["--audio-bitrate", "32", "--channels", "1"]);
    assert_eq!((stereo, mono), (2, 1));
    assert!(least * 2 < most, "{least} against {most}");
}

#[test]
fn what_it_cant_do_is_refused_before_anything_is_written() {
    for (n, extra) in [
        // fMP4 can't hold the frame that starts before the sound, and HEVC goes in fMP4.
        &["--audio-codec", "aac"][..],
        &["--audio-codec", "aac", "--offset-ms", "999"],
        // A bit rate is AAC's alone.
        &[
            "--audio-codec",
            "flac",
            "--audio-bitrate",
            "192",
            "--offset-ms",
            "1000",
        ],
        &["--audio-codec", "copy", "--audio-bitrate", "192"],
        &["--audio-bitrate", "192"],
    ]
    .into_iter()
    .enumerate()
    {
        let (out, dir) = remux(&format!("refused-{n}"), extra);
        assert_eq!(out.status.code(), Some(2), "{extra:?}");
        assert!(!dir.exists(), "{extra:?}");
    }
}

#[test]
fn mpeg_ts_names_the_sounds_language() {
    let extra = [
        "--starts",
        "0",
        "--audio-codec",
        "aac",
        "--format",
        "ts",
        "--offset-ms",
        "0",
    ];
    let (out, dir) = remux_file("h264-languages.mp4", "language", &extra);
    assert!(out.status.success(), "{:?}", out.stderr);
    let segment = std::fs::read(dir.join("seg0.ts")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let ts = pieria_ts::read(segment.as_slice(), &Limits::default()).unwrap();
    let languages = ts.programs[0].streams.iter().map(|s| s.language.as_deref());
    assert_eq!(languages.collect::<Vec<_>>(), [None, Some("deu")]);
}
