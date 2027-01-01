//! Runs the built `pieria` command on test files from the other crates, as a host would.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use pieria_core::Limits;
use pieria_probe::{Report, probe};

fn file(crate_name: &str, name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(crate_name)
        .join("tests/files")
        .join(name)
}

fn pieria(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn prints_each_containers_report_as_json_that_reads_back_the_same() {
    for (crate_name, name) in [
        ("pieria-mkv", "h264-aac-srt.mkv"),
        ("pieria-mp4", "h264-aac-text.mp4"),
        ("pieria-mp4", "h264-aac-fragmented.mp4"),
        ("pieria-ts", "hevc-ac3.m2ts"),
        ("pieria-headers", "dv-apple.mov"),
    ] {
        let path = file(crate_name, name);
        let out = pieria(&["probe".as_ref(), path.as_os_str()]);
        assert!(out.status.success(), "{name}");
        assert!(out.stderr.is_empty(), "{name}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(stdout.lines().count(), 1, "{name}: one line");
        let printed: Report = serde_json::from_str(&stdout).unwrap();
        let direct = probe(&std::fs::File::open(&path).unwrap(), &Limits::default()).unwrap();
        assert_eq!(printed, direct, "{name}");
    }
}

#[test]
fn names_codecs_containers_and_kinds_in_lower_case() {
    let path = file("pieria-mkv", "h264-aac-srt.mkv");
    let out = pieria(&["probe".as_ref(), path.as_os_str()]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["container"], "matroska");
    assert_eq!(json["streams"][0]["codec"], "h264");
    assert_eq!(json["streams"][0]["details"]["kind"], "video");
    assert_eq!(
        json["streams"][0]["details"]["profile_name"],
        "Constrained Baseline"
    );
    assert_eq!(json["streams"][1]["details"]["profile"], "aac_lc");
    assert_eq!(json["schema"], 1);
}

#[test]
fn prints_a_files_tags_by_their_lower_case_names() {
    for name in ["book.mka", "book.mp3", "book.opus"] {
        let path = file("pieria-probe", name);
        let out = pieria(&["probe".as_ref(), path.as_os_str()]);
        assert!(out.status.success(), "{name}");
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["tags"]["narrator"], "Book Narrator", "{name}");
        assert_eq!(json["tags"]["album_artist"], "Book Artist", "{name}");
        let printed: Report = serde_json::from_value(json).unwrap();
        let direct = probe(&std::fs::File::open(&path).unwrap(), &Limits::default()).unwrap();
        assert_eq!(printed, direct, "{name}");
    }
}

#[test]
fn prints_raw_audio_reports_with_their_kinds_names() {
    for (crate_name, name, container) in [
        ("pieria-audio", "flac.flac", "flac"),
        ("pieria-audio", "pcm.wav", "wave"),
        ("pieria-audio", "pcm.aiff", "aiff"),
        ("pieria-audio", "wavpack.wv", "wavpack"),
        ("pieria-audio", "mp3.mp3", "mp3"),
        ("pieria-audio", "aac.aac", "adts"),
        ("pieria-audio", "ac3.ac3", "ac3"),
        ("pieria-audio", "eac3.eac3", "eac3"),
        ("pieria-audio", "dts.dts", "dts"),
        ("pieria-audio", "truehd.thd", "truehd"),
    ] {
        let path = file(crate_name, name);
        let out = pieria(&["probe".as_ref(), path.as_os_str()]);
        assert!(out.status.success(), "{name}");
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["container"], container, "{name}");
        let printed: Report = serde_json::from_value(json).unwrap();
        let direct = probe(&std::fs::File::open(&path).unwrap(), &Limits::default()).unwrap();
        assert_eq!(printed, direct, "{name}");
    }
}

#[test]
fn reads_a_report_saved_before_rotations_were_reported() {
    let out = pieria(&[
        "probe".as_ref(),
        file("pieria-probe", "turned-mirrored90.mp4").as_os_str(),
    ]);
    let mut json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let details = json["streams"][0]["details"].as_object_mut().unwrap();
    assert_eq!(details.remove("rotation"), Some(90.into()));
    assert_eq!(details.remove("mirrored"), Some(true.into()));
    let report: Report = serde_json::from_value(json).unwrap();
    let pieria_probe::Details::Video(v) = &report.streams[0].details else {
        panic!("the first stream is the video");
    };
    assert_eq!((v.rotation, v.mirrored), (None, false));
}

#[test]
fn refuses_jobs_a_raw_audio_file_has_nothing_for_with_status_4() {
    let path = file("pieria-audio", "aac.aac");
    let dir = std::env::temp_dir().join(format!("pieria-cli-raw-{}", std::process::id()));
    let out = dir.join("out.mkv");
    let p = |s: &'static str| std::ffi::OsStr::new(s);
    let runs: [Vec<&std::ffi::OsStr>; 5] = [
        vec![p("keyframes"), path.as_os_str()],
        vec![p("subtitles"), path.as_os_str(), p("--to"), p("webvtt")],
        vec![
            p("subtitles"),
            path.as_os_str(),
            p("--pictures"),
            dir.as_os_str(),
        ],
        vec![
            p("remux"),
            path.as_os_str(),
            dir.as_os_str(),
            p("--audio"),
            p("0"),
            p("--starts"),
            p("0"),
        ],
        vec![
            p("remux"),
            path.as_os_str(),
            out.as_os_str(),
            p("--format"),
            p("mkv"),
        ],
    ];
    for args in runs {
        let run = pieria(&args);
        assert_eq!(run.status.code(), Some(4), "{args:?}");
    }
    assert!(!out.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn says_by_its_status_why_it_couldnt_describe_a_file() {
    let dir = std::env::temp_dir().join(format!("pieria-cli-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Not a media file: 4.
    let text = dir.join("notes.txt");
    std::fs::write(&text, b"just some text, not a media file").unwrap();
    // A Matroska file cut short: 5.
    let cut = dir.join("cut.mkv");
    let whole = std::fs::read(file("pieria-mkv", "h264-aac-srt.mkv")).unwrap();
    std::fs::write(&cut, &whole[..40]).unwrap();
    let missing = dir.join("missing.mkv");
    for (path, code) in [(&missing, 3), (&text, 4), (&cut, 5)] {
        let out = pieria(&["probe".as_ref(), path.as_os_str()]);
        assert_eq!(out.status.code(), Some(code), "{}", path.display());
        assert!(out.stdout.is_empty());
        let message = String::from_utf8(out.stderr).unwrap();
        assert!(message.starts_with("pieria: "));
        // The message never names the file.
        assert!(!message.contains(&*dir.to_string_lossy()));
    }
    assert_eq!(pieria(&["frobnicate".as_ref()]).status.code(), Some(2));
    let version = pieria(&["--version".as_ref()]);
    assert!(
        String::from_utf8(version.stdout)
            .unwrap()
            .starts_with("pieria ")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A host tells from the version whether the build converts Dolby Vision profile 5.
#[test]
fn the_version_says_whether_profile_5_is_built_in() {
    let version = String::from_utf8(pieria(&["--version".as_ref()]).stdout).unwrap();
    let built_with = match cfg!(feature = "dolby-vision-5") {
        true => "+dolby-vision-5",
        false => "",
    };
    let number = env!("CARGO_PKG_VERSION");
    assert_eq!(version, format!("pieria {number}{built_with}\n"));
}

#[test]
fn prints_a_video_streams_keyframes() {
    let path = file("pieria-ts", "hevc-ac3.m2ts");
    let out = pieria(&["keyframes".as_ref(), path.as_os_str()]);
    assert!(out.status.success());
    let printed: pieria_probe::KeyframeList = serde_json::from_slice(&out.stdout).unwrap();
    let direct = pieria_probe::keyframes(
        &std::fs::File::open(&path).unwrap(),
        &Limits::default(),
        None,
    )
    .unwrap();
    assert_eq!(printed, direct);
    assert_eq!(printed.keyframes.len(), 2);
    // A stream by its place, and one that isn't video: 4.
    let out = pieria(&["keyframes".as_ref(), path.as_os_str(), "0".as_ref()]);
    assert!(out.status.success());
    let out = pieria(&["keyframes".as_ref(), path.as_os_str(), "1".as_ref()]);
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(
        pieria(&["keyframes".as_ref(), path.as_os_str(), "x".as_ref()])
            .status
            .code(),
        Some(2)
    );
}

/// A new, empty folder for one test's output.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pieria-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The files named, joined into one.
fn joined(dir: &Path, names: &[&str]) -> Vec<u8> {
    names
        .iter()
        .flat_map(|n| std::fs::read(dir.join(n)).unwrap())
        .collect()
}

#[test]
fn copies_h264_into_ts_segments_and_hevc_into_fmp4_ones() {
    for (name, fmp4, offset_ns) in [
        ("h264-bframes.mkv", false, 1_400_000_000),
        ("h264-bframes.mp4", false, 1_400_000_000),
        ("hevc-open-gop.mkv", true, 10_000_000_000),
        ("hevc-open-gop.mp4", true, 10_000_000_000),
    ] {
        let path = file("pieria-remux", name);
        let dir = scratch(name);
        let mut args: Vec<&std::ffi::OsStr> = vec![
            "remux".as_ref(),
            path.as_os_str(),
            dir.as_os_str(),
            "--video".as_ref(),
            "0".as_ref(),
            "--audio".as_ref(),
            "1".as_ref(),
            "--starts".as_ref(),
            "0,2000000000".as_ref(),
        ];
        if fmp4 {
            args.extend([
                std::ffi::OsStr::new("--offset-ms"),
                std::ffi::OsStr::new("10000"),
            ]);
        }
        let out = pieria(&args);
        assert!(out.status.success(), "{name}: {:?}", out.stderr);
        let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
        let ext = if fmp4 { "m4s" } else { "ts" };
        let segments: Vec<String> = list
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(String::from)
            .collect();
        assert_eq!(
            segments,
            [format!("seg0.{ext}"), format!("seg1.{ext}")],
            "{name}"
        );
        assert!(list.ends_with("#EXT-X-ENDLIST\n"), "{name}");
        assert_eq!(list.contains("init.mp4"), fmp4, "{name}");
        // Joined, the segments read as one file with both streams and the two keyframes, at
        // 0 and 2 s on the source's timeline, moved on as ffmpeg's copies are.
        let mut parts: Vec<&str> = Vec::new();
        if fmp4 {
            parts.push("init.mp4");
        }
        let names: Vec<String> = segments.clone();
        parts.extend(names.iter().map(String::as_str));
        let whole = joined(&dir, &parts);
        let report = probe(whole.as_slice(), &Limits::default()).unwrap();
        assert_eq!(report.streams.len(), 2, "{name}");
        let keys = pieria_probe::keyframes(whole.as_slice(), &Limits::default(), Some(0)).unwrap();
        let times: Vec<i64> = keys.keyframes.iter().map(|k| k.pts_ns).collect();
        assert_eq!(times, [offset_ns, offset_ns + 2_000_000_000], "{name}");
        // From the second segment: only that segment is written.
        let restart = scratch(&format!("{name}-from-1"));
        let mut again = args.clone();
        again[2] = restart.as_os_str();
        again.extend([std::ffi::OsStr::new("--from"), std::ffi::OsStr::new("1")]);
        assert!(pieria(&again).status.success(), "{name}");
        let list = std::fs::read_to_string(restart.join("segments.m3u8")).unwrap();
        assert!(list.contains(&format!("seg1.{ext}")) && !list.contains(&format!("seg0.{ext}")));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&restart);
    }
}

#[test]
fn copies_dolby_vision_7_as_8_1_only_when_asked() {
    for name in [
        "dolby-vision-7-fel.mkv",
        "dolby-vision-7-mel.mp4",
        "dolby-vision-81.mp4",
    ] {
        let path = file("pieria-remux", name);
        let copy = |flag: &str| {
            let dir = scratch(&format!("{name}{flag}"));
            let out = pieria(&[
                "remux".as_ref(),
                path.as_os_str(),
                dir.as_os_str(),
                "--video".as_ref(),
                "0".as_ref(),
                "--starts".as_ref(),
                "0,500000000".as_ref(),
                "--offset-ms".as_ref(),
                "10000".as_ref(),
                flag.as_ref(),
            ]);
            assert!(out.status.success(), "{name}: {:?}", out.stderr);
            let whole = joined(&dir, &["init.mp4", "seg0.m4s", "seg1.m4s"]);
            let _ = std::fs::remove_dir_all(&dir);
            whole
        };
        let (kept, converted) = (copy("--dolby-vision"), copy("--dolby-vision-81"));
        let profile = |whole: &[u8]| {
            let report = probe(whole, &Limits::default()).unwrap();
            let pieria_probe::Details::Video(v) = &report.streams[0].details else {
                panic!("{name}: video");
            };
            v.dolby_vision
                .as_ref()
                .map(|d| (d.profile, d.compatibility))
        };
        let source = std::fs::read(&path).unwrap();
        assert_eq!(profile(&kept), profile(&source), "{name}: kept as it was");
        assert_eq!(profile(&converted), Some((8, 1)), "{name}");
        assert_eq!(
            kept == converted,
            name.contains("81"),
            "{name}: only profile 7 changes"
        );
    }
}

#[test]
fn writes_nothing_when_dolby_vision_7_cant_become_8_1() {
    // The profile 7 file with its record's RPU flag cleared: the conversion refuses it.
    let mut data = std::fs::read(file("pieria-remux", "dolby-vision-7-mel.mp4")).unwrap();
    let at = data.windows(4).position(|w| w == b"dvcC").unwrap() + 4;
    assert_eq!(data[at + 2] >> 1, 7, "a profile 7 record");
    data[at + 3] &= !0b100;
    let dir = scratch("dolby-vision-7-no-rpu");
    let input = dir.with_extension("mp4");
    std::fs::write(&input, &data).unwrap();
    let out = pieria(&[
        "remux".as_ref(),
        input.as_os_str(),
        dir.as_os_str(),
        "--video".as_ref(),
        "0".as_ref(),
        "--starts".as_ref(),
        "0,500000000".as_ref(),
        "--dolby-vision-81".as_ref(),
    ]);
    let _ = std::fs::remove_file(&input);
    assert!(!out.status.success());
    assert!(
        !dir.join("init.mp4").exists(),
        "no init.mp4 for a refused copy"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn copies_from_a_later_keyframe_with_a_codec_delay_that_isnt_whole_ticks() {
    // The H.264 track's language element (7 bytes) becomes a codec delay of 1.5 ms (7 bytes
    // too), so nothing else moves: its frames are shown 2 ms early, rounded as ffmpeg rounds
    // the delay, and the second keyframe, stored at 2 s, is at 1.998 s.
    let mut data = std::fs::read(file("pieria-remux", "h264-bframes.mkv")).unwrap();
    let language = [0x22, 0xB5, 0x9C, 0x83, b'u', b'n', b'd'];
    let at = data.windows(7).position(|w| w == language).unwrap();
    data[at..at + 7].copy_from_slice(&[0x56, 0xAA, 0x84, 0x00, 0x16, 0xE3, 0x60]);
    let input = scratch("codec-delay").with_extension("mkv");
    std::fs::write(&input, &data).unwrap();
    let copy = |name: &str, from: &str| {
        let dir = scratch(name);
        let out = pieria(&[
            "remux".as_ref(),
            input.as_os_str(),
            dir.as_os_str(),
            "--video".as_ref(),
            "0".as_ref(),
            "--audio".as_ref(),
            "1".as_ref(),
            "--starts".as_ref(),
            "-2000000,1998000000".as_ref(),
            "--from".as_ref(),
            from.as_ref(),
        ]);
        assert!(out.status.success(), "from {from}: {:?}", out.stderr);
        let segment = std::fs::read(dir.join("seg1.ts")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        segment
    };
    let (whole, restarted) = (copy("codec-delay-0", "0"), copy("codec-delay-1", "1"));
    let _ = std::fs::remove_file(&input);
    // The same video packets but for the continuity counters, which start again in a restart,
    // and as many audio PES packets. The audio's times are counted again from the first frame
    // after the keyframe, as ffmpeg's own restart counts them (`docs/decisions/remux.md`).
    let packets = |ts: &[u8], pid: u16| -> Vec<Vec<u8>> {
        ts.chunks(188)
            .filter(|p| u16::from_be_bytes([p[1] & 0x1F, p[2]]) == pid)
            .map(|p| {
                let mut p = p.to_vec();
                p[3] &= 0xF0;
                p
            })
            .collect()
    };
    assert_eq!(packets(&restarted, 0x100), packets(&whole, 0x100));
    let starts = |ts: &[u8]| {
        packets(ts, 0x101)
            .iter()
            .filter(|p| p[1] & 0x40 != 0)
            .count()
    };
    assert_eq!(starts(&restarted), starts(&whole));
    // And the whole segment as ffmpeg's restart from that keyframe wrote it, without its
    // service description table.
    let ffmpeg = std::fs::read(file("pieria-remux", "h264-bframes-delay-from1.0.ts")).unwrap();
    let ffmpeg: Vec<u8> = ffmpeg
        .chunks(188)
        .filter(|p| u16::from_be_bytes([p[1] & 0x1F, p[2]]) != 0x11)
        .flatten()
        .copied()
        .collect();
    assert!(restarted == ffmpeg, "ffmpeg's restart");
    let keys = pieria_probe::keyframes(restarted.as_slice(), &Limits::default(), Some(0)).unwrap();
    assert_eq!(keys.keyframes[0].pts_ns, 1_400_000_000 + 1_998_000_000);
}

/// Every file in `dir`, by name, with its bytes.
fn files_in(dir: &Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (e.file_name(), std::fs::read(e.path()).unwrap())
        })
        .collect();
    files.sort();
    files
}

#[test]
fn copies_the_same_bytes_on_one_thread_as_on_several() {
    for (name, format) in [
        ("h264-bframes.mkv", "ts"),
        ("h264-bframes.mp4", "fmp4"),
        ("hevc-open-gop.mkv", "fmp4"),
        ("hevc-open-gop.mp4", "fmp4"),
    ] {
        let path = file("pieria-remux", name);
        let copies: Vec<_> = ["1", "2", "4"]
            .iter()
            .map(|threads| {
                let dir = scratch(&format!("{name}-threads-{threads}"));
                let out = pieria(&[
                    "remux".as_ref(),
                    path.as_os_str(),
                    dir.as_os_str(),
                    "--video".as_ref(),
                    "0".as_ref(),
                    "--audio".as_ref(),
                    "1".as_ref(),
                    "--starts".as_ref(),
                    "0,2000000000".as_ref(),
                    "--format".as_ref(),
                    format.as_ref(),
                    "--offset-ms".as_ref(),
                    "10000".as_ref(),
                    "--threads".as_ref(),
                    threads.as_ref(),
                ]);
                assert!(out.status.success(), "{name}: {:?}", out.stderr);
                let files = files_in(&dir);
                let _ = std::fs::remove_dir_all(&dir);
                files
            })
            .collect();
        assert!(copies[0].len() >= 3, "{name}");
        assert_eq!(copies[0], copies[1], "{name}");
        assert_eq!(copies[0], copies[2], "{name}");
    }
}

#[test]
fn measures_the_same_loudness_on_one_thread_as_on_several() {
    let folder = file("pieria-audio", "");
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| !n.ends_with(".txt") && !n.ends_with(".sh"))
        .collect();
    names.sort();
    for name in &names {
        let path = folder.join(name);
        let run = |threads: &str| {
            pieria(&[
                "loudness".as_ref(),
                "--threads".as_ref(),
                threads.as_ref(),
                path.as_os_str(),
            ])
        };
        let one = run("1");
        for threads in ["2", "4"] {
            let many = run(threads);
            assert_eq!(one.status.code(), many.status.code(), "{name}");
            assert_eq!(one.stdout, many.stdout, "{name}");
        }
    }
    let all: Vec<PathBuf> = ["flac.flac", "ac3.mka", "dts.mp4"]
        .iter()
        .map(|n| folder.join(n))
        .collect();
    let album = |threads: &str| {
        let mut args: Vec<&std::ffi::OsStr> = vec![
            "loudness".as_ref(),
            "--threads".as_ref(),
            threads.as_ref(),
            "--album".as_ref(),
        ];
        args.extend(all.iter().map(|p| p.as_os_str()));
        pieria(&args).stdout
    };
    assert!(!album("1").is_empty());
    assert_eq!(album("1"), album("3"));
}

#[test]
fn refuses_a_copy_it_cant_make_with_status_4() {
    // Nothing is copied from a program stream.
    let path = file("pieria-ts", "ps-ac3.vob");
    let dir = scratch("ps-input");
    let out = pieria(&[
        "remux".as_ref(),
        path.as_os_str(),
        dir.as_os_str(),
        "--video".as_ref(),
        "0".as_ref(),
        "--starts".as_ref(),
        "0".as_ref(),
    ]);
    assert_eq!(out.status.code(), Some(4));
    let _ = std::fs::remove_dir_all(&dir);
}

fn subtitles(path: &Path, stream: Option<&str>, to: &str) -> Output {
    let mut args: Vec<&std::ffi::OsStr> = vec!["subtitles".as_ref(), path.as_os_str()];
    args.extend(stream.map(std::ffi::OsStr::new));
    args.extend([std::ffi::OsStr::new("--to"), std::ffi::OsStr::new(to)]);
    pieria(&args)
}

#[test]
fn converts_subtitle_files_and_embedded_tracks_alike() {
    let srt = file("pieria-subs", "styled.srt");
    let mkv = file("pieria-subs", "text-tracks.mkv");
    let mp4 = file("pieria-subs", "timed-text.mp4");
    for to in ["webvtt", "ass"] {
        let from_file = subtitles(&srt, None, to);
        assert!(from_file.status.success() && from_file.stderr.is_empty());
        // The SubRip track muxed from the same file gives the same output.
        assert_eq!(
            subtitles(&mkv, Some("1"), to).stdout,
            from_file.stdout,
            "{to}"
        );
        assert_eq!(
            subtitles(&srt, Some("0"), to).stdout,
            from_file.stdout,
            "{to}"
        );
    }
    let vtt = subtitles(&mp4, Some("1"), "webvtt");
    assert_eq!(vtt.stdout, subtitles(&srt, None, "webvtt").stdout);
    // Without a stream, a container's first subtitle stream.
    assert_eq!(subtitles(&mkv, None, "webvtt").stdout, vtt.stdout);
    let webvtt = subtitles(&mkv, Some("4"), "webvtt");
    let from_file = subtitles(&file("pieria-subs", "cues.vtt"), None, "webvtt");
    assert_eq!(webvtt.stdout, from_file.stdout);
    assert!(webvtt.stdout.starts_with(b"WEBVTT\n"));
}

#[test]
fn copies_ass_and_ssa_tracks_out_with_their_scripts() {
    let mkv = file("pieria-subs", "text-tracks.mkv");
    for (stream, name) in [("2", "script.ass"), ("3", "old.ssa")] {
        let original = subtitles(&mkv, Some(stream), "original");
        assert!(original.status.success(), "{name}");
        assert_eq!(original.stdout, subtitles(&mkv, Some(stream), "ass").stdout);
        let from_file = subtitles(&file("pieria-subs", name), None, "original");
        assert_eq!(original.stdout, from_file.stdout, "{name}");
        assert!(original.stdout.starts_with(b"[Script Info]\n"));
    }
    // Other tracks have no script of their own.
    assert_eq!(
        subtitles(&mkv, Some("1"), "original").status.code(),
        Some(4)
    );
}

#[test]
fn says_why_a_track_cant_be_converted() {
    let mkv = file("pieria-subs", "text-tracks.mkv");
    let srt = file("pieria-subs", "styled.srt");
    let video = subtitles(&mkv, Some("0"), "webvtt");
    assert_eq!(video.status.code(), Some(4));
    assert_eq!(subtitles(&mkv, Some("9"), "webvtt").status.code(), Some(4));
    assert_eq!(subtitles(&srt, Some("1"), "webvtt").status.code(), Some(4));
    assert_eq!(subtitles(&srt, None, "srt").status.code(), Some(2));
    assert_eq!(subtitles(&srt, Some("x"), "ass").status.code(), Some(2));
    let no_format = pieria(&["subtitles".as_ref(), srt.as_os_str()]);
    assert_eq!(no_format.status.code(), Some(2));
    let missing = subtitles(Path::new("/nonexistent/a.srt"), None, "ass");
    assert_eq!(missing.status.code(), Some(3));
    // Bytes that are neither subtitles nor a container Pieria reads.
    let junk = file("pieria-subs", "make.sh");
    assert_eq!(subtitles(&junk, None, "webvtt").status.code(), Some(4));
}

#[test]
fn lists_and_saves_a_videos_fonts() {
    let mkv = file("pieria-subs", "text-tracks.mkv");
    let out = pieria(&["fonts".as_ref(), mkv.as_os_str()]);
    assert!(out.status.success());
    let listed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        listed,
        serde_json::json!([
            {"index": 5, "file_name": "Title Font.ttf", "mime_type": "font/ttf", "size": 32},
            {"index": 6, "file_name": "sign", "mime_type": "font/otf", "size": 33},
        ])
    );
    let dir = std::env::temp_dir().join(format!("pieria-fonts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let saved = pieria(&["fonts".as_ref(), mkv.as_os_str(), dir.as_os_str()]);
    assert_eq!(saved.stdout, out.stdout);
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, vec!["font5", "font6"]);
    assert_eq!(
        std::fs::read(dir.join("font5")).unwrap(),
        b"A stand-in for a TrueType font.\n"
    );
    std::fs::remove_dir_all(&dir).unwrap();
    // A file without attachments has no fonts.
    let mp4 = file("pieria-subs", "timed-text.mp4");
    let none = pieria(&["fonts".as_ref(), mp4.as_os_str()]);
    assert_eq!(none.stdout, b"[]\n");
}

#[test]
fn prints_the_silences_silencedetect_finds() {
    let path = file("pieria-silence", "s16.wav");
    let out = pieria(&[
        "silence".as_ref(),
        "--noise".as_ref(),
        "-30dB".as_ref(),
        "--duration".as_ref(),
        "0.05".as_ref(),
        path.as_os_str(),
    ]);
    assert!(out.status.success(), "{out:?}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    // ffmpeg's: silences from 0.15 to 0.65025, 0.75 to 0.95025 and 1.05 to the end, 1.3 s.
    let starts: Vec<f64> = json["silences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["start"].as_f64().unwrap())
        .collect();
    assert_eq!(starts, [0.15, 0.75, 1.05]);
    assert_eq!(json["silences"][0]["end"].as_f64(), Some(0.65025));
    assert_eq!(json["silences"][2]["end"].as_f64(), Some(1.3));
    assert_eq!(
        (json["samples"].as_u64(), json["sample_rate"].as_u64()),
        (Some(5200), Some(4000))
    );
    for bad in [
        &["--noise", "0"][..],
        &["--duration", "0"],
        &["--noise", "loud"],
    ] {
        let mut args: Vec<&std::ffi::OsStr> = vec!["silence".as_ref()];
        args.extend(bad.iter().map(std::ffi::OsStr::new));
        args.push(path.as_os_str());
        assert_eq!(pieria(&args).status.code(), Some(2), "{bad:?}");
    }
}

#[test]
fn prints_ssim_per_frame_and_plane() {
    let source = file("pieria-quality", "source8.yuv");
    let noise = file("pieria-quality", "noise8.yuv");
    let odd = file("pieria-quality", "odd8.yuv");
    let ssim = |a: &Path, b: &Path, extra: &[&str]| {
        let mut args: Vec<&std::ffi::OsStr> = vec!["ssim".as_ref(), a.as_os_str()];
        let size = ["--width", "64", "--height", "36", "--format", "yuv420p"];
        args.extend(size.iter().chain(extra).map(std::ffi::OsStr::new));
        args.push(b.as_os_str());
        pieria(&args)
    };
    let out = ssim(&source, &noise, &["--window", "8x8"]);
    assert!(out.status.success(), "{out:?}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["window"], "8x8");
    assert_eq!(json["frames"].as_array().unwrap().len(), 3);
    // ffmpeg's ssim filter gave Y 0.691371 and All 0.734173 for the first frame.
    let y = json["frames"][0]["y"].as_f64().unwrap();
    let all = json["frames"][0]["all"].as_f64().unwrap();
    assert!(
        (y - 0.691371).abs() < 2e-6 && (all - 0.734173).abs() < 2e-6,
        "{json}"
    );
    let same = ssim(&source, &source, &["--threads", "1"]);
    let json: serde_json::Value = serde_json::from_slice(&same.stdout).unwrap();
    assert_eq!(
        (json["window"].as_str(), json["mean"]["all"].as_f64()),
        (Some("gaussian"), Some(1.0))
    );
    let different = ssim(&source, &odd, &[]);
    assert_eq!(different.status.code(), Some(5), "{different:?}");
    assert!(String::from_utf8_lossy(&different.stderr).contains("differ in length"));
    for bad in [
        &["--window", "9x9"][..],
        &["--format", "rgb24"],
        &["--width", "0"],
    ] {
        assert_eq!(ssim(&source, &noise, bad).status.code(), Some(2), "{bad:?}");
    }
}

#[test]
fn prints_nmr_snr_and_each_band() {
    let source = file("pieria-quality", "nmr-source.f32");
    let aac = file("pieria-quality", "nmr-aac.f32");
    let nmr = |a: &Path, b: &Path, extra: &[&str]| {
        let mut args: Vec<&std::ffi::OsStr> = vec!["nmr".as_ref(), a.as_os_str()];
        let layout = ["--channels", "2", "--rate", "48000"];
        args.extend(layout.iter().chain(extra).map(std::ffi::OsStr::new));
        args.push(b.as_os_str());
        pieria(&args)
    };
    let out = nmr(&source, &aac, &["--delay", "1024"]);
    assert!(out.status.success(), "{out:?}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    // A 64-bit NumPy implementation of the measure gave 6.9994 dB and 16.6831 dB.
    let (snr, value) = (json["snr"].as_f64().unwrap(), json["nmr"].as_f64().unwrap());
    assert!(
        (snr - 6.9994).abs() < 1e-3 && (value - 16.6831).abs() < 1e-3,
        "{json}"
    );
    assert_eq!(json["frames"].as_u64(), Some(20));
    let bands = json["bands"].as_array().unwrap();
    assert_eq!(
        (bands.len(), bands[23]["from"].as_u64()),
        (26, Some(12_000))
    );
    // Without the delay the copy isn't lined up with its source.
    let late = nmr(&source, &aac, &["--threads", "1"]);
    let json: serde_json::Value = serde_json::from_slice(&late.stdout).unwrap();
    assert!(json["snr"].as_f64().unwrap() < 0.0, "{json}");
    let short = nmr(&source, &aac, &["--delay", "4096"]);
    assert_eq!(short.status.code(), Some(5), "{short:?}");
    assert!(String::from_utf8_lossy(&short.stderr).contains("no sample to compare"));
    let low = nmr(&source, &aac, &["--rate", "32000"]);
    assert_eq!(low.status.code(), Some(4), "{low:?}");
    for (bad, says) in [
        (
            &["--channels", "0"][..],
            "--channels wants a whole number from 1 to 65535",
        ),
        (
            &["--delay", "-1"],
            "--delay wants a whole number of samples",
        ),
        (&["--rate", "fast"], "--rate wants a whole number above 0"),
        (&["--window", "8x8"], "unknown option --window"),
    ] {
        let out = nmr(&source, &aac, bad);
        assert_eq!(out.status.code(), Some(2), "{bad:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(stderr.trim_end(), format!("pieria: {says}"), "{bad:?}");
    }
    // At 96 kHz no bin falls in the bands from 200, 400 and 770 Hz: they aren't listed.
    let out = nmr(&source, &aac, &["--delay", "1024", "--rate", "96000"]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let from: Vec<u64> = json["bands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["from"].as_u64().unwrap())
        .collect();
    assert_eq!(from.len(), 23, "{json}");
    assert!(![200, 400, 770].iter().any(|f| from.contains(f)), "{json}");
    assert!(
        json["bands"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["nmr"].is_f64()),
        "{json}"
    );
}

/// Runs `gpu-decode INPUT -o OUT --api API` on `crate_name`'s test file, and gives what it wrote.
fn decode_vc1(crate_name: &str, input: &str, api: &str) -> (Output, Vec<u8>) {
    let path = file(crate_name, input);
    let dir = scratch("vc1-decode");
    std::fs::create_dir_all(&dir).unwrap();
    let output = dir.join("out.yuv");
    let out = pieria(&[
        "gpu-decode".as_ref(),
        path.as_os_str(),
        "-o".as_ref(),
        output.as_os_str(),
        "--api".as_ref(),
        api.as_ref(),
    ]);
    let frames = std::fs::read(&output).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    (out, frames)
}

#[test]
fn decodes_vc1_on_the_processor_and_never_through_vulkan_video() {
    // `auto` takes the processor whatever GPU there is. The sums (FNV-1a) are of ffmpeg's frames.
    for (input, sum) in [
        ("advanced-all.vc1", 0x156b_14b5_4997_6cca_u64),
        ("interlaced-all.vc1", 0x939b_4791_2592_af2d),
    ] {
        for api in ["auto", "cpu"] {
            let (out, frames) = decode_vc1("pieria-vc1", input, api);
            assert!(out.status.success(), "{input} through {api}: {out:?}");
            let got = frames.iter().fold(0xcbf2_9ce4_8422_2325, |h: u64, &b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            });
            assert_eq!((frames.len(), got), (101_376, sum), "{input} through {api}");
        }
    }
    // Vulkan Video has no VC-1, and needs no GPU to say so.
    for input in ["vc1-advanced.mkv", "vc1-main.mkv", "vc1-advanced.vc1"] {
        let (out, _) = decode_vc1("pieria-probe", input, "vulkan");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(4), "{input}: {stderr}");
        // The gating's own refusal, not the container's of a codec it doesn't recognise.
        assert!(stderr.contains(VC1_GATED), "{input}: {stderr}");
    }
}

/// What `auto` says where no driver VP9 was seen to decode exactly through is here, or where
/// its pictures are processed and no such Vulkan Video driver is.
const VP9_UNCHOSEN: &str = "auto decodes VP9 only through NVIDIA's Vulkan Video driver or \
     Intel's VA-API driver (iHD)";
const VP9_UNPROCESSED: &str = "auto processes VP9 pictures only on a GPU whose Vulkan Video \
     driver is NVIDIA's";

#[test]
fn decodes_vp9_under_auto_only_through_a_driver_seen_to_decode_it_exactly() {
    // `--device` numbers Vulkan's devices; one that isn't NVIDIA's offering VP9 is refused, on
    // any machine, and so are processed pictures on it.
    let ivf = file("pieria-headers", "vp9/altref.ivf");
    let dir = scratch("vp9-refused");
    std::fs::create_dir_all(&dir).unwrap();
    let output = dir.join("out.yuv");
    for (extra, refusal) in [
        (&[][..], VP9_UNCHOSEN),
        (&["--scale", "128x72"][..], VP9_UNPROCESSED),
    ] {
        let mut args = vec![
            "gpu-decode".as_ref(),
            ivf.as_os_str(),
            "-o".as_ref(),
            output.as_os_str(),
            "--api".as_ref(),
            "auto".as_ref(),
            "--device".as_ref(),
            "99".as_ref(),
        ];
        args.extend(extra.iter().map(std::ffi::OsStr::new));
        let out = pieria(&args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(4), "{extra:?}: {stderr}");
        assert!(stderr.contains(refusal), "{extra:?}: {stderr}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn transcodes_vp9_through_the_interface_gpu_decode_would_choose() {
    let path = file("pieria-cli", "vp9-altref-256x144.webm");
    for (extra, refusal) in [
        (&["--api", "auto", "--device", "99"][..], VP9_UNCHOSEN),
        (
            &["--api", "auto", "--device", "99", "--height", "72"][..],
            VP9_UNPROCESSED,
        ),
    ] {
        let dir = scratch("vp9-transcode-refused");
        let mut args = vec!["transcode".as_ref(), path.as_os_str(), dir.as_os_str()];
        let flags = ["--video", "0", "--starts", "0", "--codec", "h264"];
        args.extend(flags.iter().chain(extra).map(std::ffi::OsStr::new));
        let out = pieria(&args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(4), "{extra:?}: {stderr}");
        assert!(stderr.contains(refusal), "{extra:?}: {stderr}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// What `gpu-decode` and `transcode` say where the interface named has no VC-1.
const VC1_GATED: &str = "VC-1 is decoded only with --api vaapi or --api nvdec";

#[test]
fn transcodes_vc1_only_through_an_interface_named_for_it() {
    let path = file("pieria-probe", "vc1-advanced.mkv");
    let dir = scratch("vc1-transcode-refused");
    let out = pieria(&[
        "transcode".as_ref(),
        path.as_os_str(),
        dir.as_os_str(),
        "--video".as_ref(),
        "0".as_ref(),
        "--starts".as_ref(),
        "0".as_ref(),
        "--codec".as_ref(),
        "h264".as_ref(),
        "--api".as_ref(),
        "vulkan".as_ref(),
    ]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(4), "{stderr}");
    assert!(stderr.contains(VC1_GATED), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs `transcode INPUT DIR --video 0 --starts 0 --codec h264 EXTRA` on `crate_name`'s test
/// file `input`, into a folder named after `name`.
fn transcode_to_h264(name: &str, (crate_name, input): (&str, &str), extra: &[&str]) -> Output {
    let path = file(crate_name, input);
    let dir = scratch(name);
    let mut args = vec!["transcode".as_ref(), path.as_os_str(), dir.as_os_str()];
    let flags = ["--video", "0", "--starts", "0", "--codec", "h264"];
    args.extend(flags.iter().chain(extra).map(std::ffi::OsStr::new));
    let out = pieria(&args);
    let _ = std::fs::remove_dir_all(&dir);
    out
}

#[test]
fn auto_transcodes_vc1_no_gpu_was_seen_to_decode_exactly_on_the_processor() {
    // Whatever the machine has: the Main profile goes to the processor where NVDEC is and where
    // it isn't, and `--device` under `auto` numbers Vulkan's devices, which have no VC-1.
    for extra in [
        &["--api", "auto"][..],
        &[][..],
        &["--api", "auto", "--device", "0"][..],
    ] {
        let flags = [extra, &["--encoder", "cpu"]].concat();
        let out = transcode_to_h264("vc1-auto", ("pieria-probe", "vc1-main.mkv"), &flags);
        assert!(out.status.success(), "{extra:?}: {out:?}");
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["decode_api"], "cpu", "{extra:?}: {json}");
        assert_eq!(json["pictures"], 2, "{extra:?}: {json}");
    }
}

#[test]
fn transcode_takes_nvdec_by_name() {
    // Understood (not status 2), with processing too: transcoded where an NVIDIA GPU is, and
    // status 4 where NVIDIA's libraries aren't. Real streams only: the VC-1 test files hold
    // filler for pictures, which no driver is to be handed.
    for (input, extra) in [
        ("av1-access-256x144.webm", &["--api", "nvdec"][..]),
        (
            "vp9-altref-256x144.webm",
            &["--api", "nvdec", "--height", "72"][..],
        ),
        ("h264-pyramid-176x144.mkv", &["--api", "nvdec"][..]),
        ("mpeg2-interlaced-176x144.mkv", &["--api", "nvdec"][..]),
    ] {
        let out = transcode_to_h264("nvdec-named", ("pieria-cli", input), extra);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let code = out.status.code();
        assert!(matches!(code, Some(0 | 4)), "{input} {extra:?}: {stderr}");
        assert!(
            !stderr.contains("pieria transcode FILE"),
            "{input}: {stderr}"
        );
        assert!(!stderr.contains("NVDEC decodes only"), "{input}: {stderr}");
    }
    // MPEG-1 has no NVDEC decoder in Pieria: refused whatever the machine has.
    let mpeg1 = ("pieria-ts", "mpeg1-video.mpg");
    let out = transcode_to_h264("mpeg1-nvdec", mpeg1, &["--api", "nvdec"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(4), "{stderr}");
    assert!(
        stderr.contains("NVDEC decodes only MPEG-2's Main and Simple profiles"),
        "{stderr}"
    );
}

#[test]
fn prints_a_streams_packets_within_intervals() {
    let path = file("pieria-probe", "packets.mp4");
    let out = pieria(&[
        "packets".as_ref(),
        path.as_os_str(),
        "0".as_ref(),
        "--intervals".as_ref(),
        "1.95%+#1,2.5%+0.3".as_ref(),
    ]);
    assert!(out.status.success());
    let printed: pieria_probe::PacketList = serde_json::from_slice(&out.stdout).unwrap();
    // The keyframe at 1.5 s, then the stretch from the keyframe at 2.5 s, as ffprobe gives it.
    assert_eq!(printed.packets[0].pts_ns, Some(1_500_000_000));
    assert_eq!(printed.packets[0].dts_ns, Some(1_417_000_000));
    assert!(printed.packets[0].keyframe);
    assert_eq!(printed.packets.len(), 8);
    let intervals = [
        pieria_probe::Interval {
            start_ns: Some(1_950_000_000),
            end: pieria_probe::End::Packets(1),
        },
        pieria_probe::Interval {
            start_ns: Some(2_500_000_000),
            end: pieria_probe::End::After(300_000_000),
        },
    ];
    let source = std::fs::File::open(&path).unwrap();
    let direct = pieria_probe::packets(&source, &Limits::default(), Some(0), &intervals).unwrap();
    assert_eq!(printed, direct);
    // Intervals it can't read: status 2.
    let bad = pieria(&[
        "packets".as_ref(),
        path.as_os_str(),
        "--intervals".as_ref(),
        "1.5%+#x".as_ref(),
    ]);
    assert_eq!(bad.status.code(), Some(2));
}
