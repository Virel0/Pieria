//! `pieria transcode` on a GPU, with the small test files `gpu-decode`'s tests use: segments start
//! with an IDR picture at their starts, hold every picture once with its file's time, and a run
//! from a later segment makes the same segments.

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_core::Limits;

use super::*;

mod mpeg2;
mod program_streams;
mod ten_bits;
mod undecoded;
mod vp9;

const MS: i64 = 1_000_000;

pub(super) fn file(name: &str) -> OsString {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
        .into_os_string()
}

/// Runs `transcode FILE DIR --video 0 --starts STARTS EXTRA` into a fresh folder.
fn run(name: &str, input: &str, starts: &str, extra: &[&str]) -> (PathBuf, Summary) {
    let dir = std::env::temp_dir().join(format!(
        "pieria-transcode-gpu-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let mut args: Vec<OsString> = vec![file(input), dir.clone().into_os_string()];
    for a in ["--video", "0", "--starts", starts].iter().chain(extra) {
        args.push(OsString::from(a));
    }
    let o = options::options(&args).unwrap();
    let summary = transcode(&o).unwrap_or_else(|f| panic!("{name}: {} {}", f.code, f.message));
    (dir, summary)
}

/// Each video PES packet's time in a segment, in 90 kHz ticks less the muxer's 1.4 s, and
/// whether it starts with an IDR picture (after its delimiter and parameter sets).
fn ts_pictures(path: &std::path::Path, hevc: bool) -> Vec<(i64, bool)> {
    let limits = Limits::default();
    let data = std::fs::read(path).unwrap();
    let ts = pieria_ts::read(&data, &limits).unwrap();
    let mut out = Vec::new();
    pieria_ts::each_payload(&data, &ts, 0x100, &limits, |p| {
        let units = pieria_headers::nal::annex_b(&p.data);
        let idr = units.iter().any(|u| {
            if hevc {
                matches!((u[0] >> 1) & 0x3F, 19 | 20)
            } else {
                u[0] & 0x1F == 5
            }
        });
        out.push((p.pts.unwrap() as i64 - 126_000, idr));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

/// The source's pictures' times on the file's timeline as `pieria remux` reads them, in 90 kHz
/// ticks, in presentation order.
pub(super) fn source_times(input: &str) -> Vec<i64> {
    let limits = Limits::default();
    let source = open(&file(input)).unwrap();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let read = Read::open(&source, &report.container, &limits).unwrap();
    let file = read.file();
    let stream = &report.streams[0];
    let tracks = Tracks {
        video: stream.id,
        audio: None,
        reorder_frames: 0,
        frame_rate: (24, 1),
        audio_samples: None,
    };
    let (clock, _) = pieria_remux::clocks(&file, &tracks).unwrap();
    let mut times = Vec::new();
    pieria_remux::each_packet(&source, &file, &tracks, None, &limits, |p| {
        let ns = i128::from(p.pts) * 1_000_000_000 / i128::from(clock.timescale);
        times.push(hls::ticks(ns as i64, 90_000));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    times.sort_unstable();
    times
}

fn check_ts(dir: &std::path::Path, input: &str, starts: &[i64], from: usize, hevc: bool) {
    let times = source_times(input);
    let mut seen = Vec::new();
    for (n, &start) in starts.iter().enumerate().skip(from) {
        let pictures = ts_pictures(&dir.join(format!("seg{n}.ts")), hevc);
        let (first, idr) = pictures[0];
        assert!(idr, "segment {n} doesn't start with an IDR picture");
        assert!(pictures[1..].iter().all(|&(_, idr)| !idr), "segment {n}");
        // Its first picture is the first shown at or after its start.
        let want = times
            .iter()
            .copied()
            .find(|&t| t * 1_000_000_000 / 90_000 >= start)
            .unwrap();
        assert_eq!(first, want, "segment {n}");
        seen.extend(pictures.iter().map(|p| p.0));
    }
    let first = times
        .iter()
        .position(|&t| t * 1_000_000_000 / 90_000 >= starts[from])
        .unwrap();
    assert_eq!(seen, times[first..], "every picture once, with its time");
}

#[test]
#[ignore = "needs a GPU that decodes and encodes H.264"]
fn transcodes_h264_into_segments_that_start_at_their_starts() {
    let starts = [0, 400 * MS, 700 * MS];
    let (dir, summary) = run(
        "h264",
        "h264-pyramid-176x144.mkv",
        "0,400000000,700000000",
        &["--codec", "h264", "--bitrate", "500k"],
    );
    assert_eq!((summary.segments, summary.pictures), (3, 24));
    check_ts(&dir, "h264-pyramid-176x144.mkv", &starts, 0, false);
    // A run from segment 1 makes the same segments 1 and 2, with the same times.
    let (later, summary) = run(
        "h264-later",
        "h264-pyramid-176x144.mp4",
        "0,400000000,700000000",
        &["--codec", "h264", "--bitrate", "500k", "--from", "1"],
    );
    assert_eq!(summary.segments, 2);
    check_ts(&later, "h264-pyramid-176x144.mp4", &starts, 1, false);
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(later);
}

#[test]
#[ignore = "needs a GPU that decodes and encodes H.264"]
fn transcodes_transport_streams_and_avi_on_their_own_timelines() {
    for (name, first) in [
        ("h264-pyramid-176x144.ts", 1_483),
        ("h264-pyramid-176x144.m2ts", 1_483),
        ("h264-pyramid-176x144.avi", 0),
    ] {
        let starts = [first, first + 400, first + 700].map(|ms| ms * MS);
        let list = starts.map(|s| s.to_string()).join(",");
        let args = ["--codec", "h264", "--qp", "30"];
        let (dir, summary) = run("source", name, &list, &args);
        assert_eq!((summary.segments, summary.pictures), (3, 24), "{name}");
        check_ts(&dir, name, &starts, 0, false);
        let from = [&args[..], &["--from", "2"]].concat();
        let (later, _) = run("source-later", name, &list, &from);
        check_ts(&later, name, &starts, 2, false);
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(later);
    }
}

#[test]
#[ignore = "needs a GPU that encodes H.264, and a Vulkan device unless VA-API decodes MPEG-2"]
fn transcodes_mpeg2_as_it_is_and_scaled() {
    let list = "0,300000000,600000000";
    for name in ["mpeg2-open-gop-176x144.mkv", "mpeg2-interlaced-176x144.mkv"] {
        for (extra, size) in [(&[][..], (176, 144)), (&["--height", "72"], (88, 72))] {
            let args = [&["--codec", "h264", "--qp", "30"], extra].concat();
            let (dir, summary) = run("mpeg2", name, list, &args);
            assert_eq!((summary.width, summary.height), size, "{name}");
            let api = summary.decode_api;
            assert!(["cpu", "vaapi"].contains(&api), "{api}");
            assert_eq!(summary.pictures, 24);
            check_ts(&dir, name, &[0, 300 * MS, 600 * MS], 0, false);
            let from = [&args[..], &["--from", "2"]].concat();
            let (later, _) = run("mpeg2-later", name, list, &from);
            check_ts(&later, name, &[0, 300 * MS, 600 * MS], 2, false);
            let _ = std::fs::remove_dir_all(dir);
            let _ = std::fs::remove_dir_all(later);
        }
    }
}

#[test]
#[ignore = "needs a GPU that decodes H.265 and encodes H.265 through VA-API"]
fn transcodes_h265_into_fmp4_segments() {
    let (dir, summary) = run(
        "h265",
        "hevc-open-gop-176x144.mkv",
        "0,500000000",
        &[
            "--codec",
            "h265",
            "--qp",
            "30",
            "--encoder",
            "vaapi",
            "--offset-ms",
            "10000",
        ],
    );
    assert_eq!(summary.format, "fmp4");
    assert_eq!(summary.segments, 2);
    let mut whole = std::fs::read(dir.join("init.mp4")).unwrap();
    whole.extend(std::fs::read(dir.join("seg0.m4s")).unwrap());
    whole.extend(std::fs::read(dir.join("seg1.m4s")).unwrap());
    let limits = Limits::default();
    let movie = pieria_mp4::read(&whole, &limits).unwrap();
    let mut got = Vec::new();
    pieria_mp4::each_sample(&whole, &movie, &[1], None, &limits, |s| {
        got.push((s.sample.decode_time, s.sample.sync));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let times: Vec<u64> = got.iter().map(|g| g.0).collect();
    let want: Vec<u64> = source_times("hevc-open-gop-176x144.mkv")
        .iter()
        .map(|&t| 900_000 + t as u64)
        .collect();
    assert_eq!(times, want);
    let syncs: Vec<usize> = (0..got.len()).filter(|&i| got[i].1).collect();
    assert_eq!(syncs, [0, 12]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
#[ignore = "needs a GPU that decodes H.264 through Vulkan or VA-API, and an H.264 encoder"]
fn scales_on_the_gpu_before_encoding() {
    let (dir, summary) = run(
        "scaled",
        "h264-pyramid-176x144.mkv",
        "0",
        &["--codec", "h264", "--qp", "30", "--height", "72"],
    );
    assert_eq!((summary.width, summary.height), (88, 72));
    let api = summary.decode_api;
    assert!(["vulkan", "vaapi"].contains(&api), "{api}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Where Vulkan Video doesn't decode, the VA-API driver that decodes scales and changes the depth
/// too: every picture once, at its time, and the same bytes each run.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes H.264 and H.265 Main 10, encodes H.264 and \
            processes video, and no Vulkan driver that decodes them"]
fn scales_and_changes_depth_through_vaapi() {
    let ten = "hevc-main10-176x144.mkv";
    for (input, height, size) in [
        ("h264-pyramid-176x144.mkv", Some("72"), (88, 72)),
        (ten, Some("72"), (88, 72)),
        (ten, None, (176, 144)),
    ] {
        let mut extra = vec!["--codec", "h264", "--qp", "30"];
        extra.extend(height.iter().flat_map(|h| ["--height", *h]));
        let segment = || {
            let (dir, summary) = run("va-scaled", input, "0", &extra);
            assert_eq!((summary.width, summary.height), size, "{input}");
            assert_eq!((summary.decode_api, summary.bit_depth), ("vaapi", 8));
            check_ts(&dir, input, &[0], 0, false);
            let bytes = std::fs::read(dir.join("seg0.ts")).unwrap();
            let _ = std::fs::remove_dir_all(dir);
            bytes
        };
        assert_eq!(segment(), segment(), "{input}");
    }
}

/// Runs `transcode FILE OUT --video 0 EXTRA` for a whole file.
fn run_whole(name: &str, input: &str, extra: &[&str]) -> (PathBuf, Summary) {
    let out = std::env::temp_dir().join(format!(
        "pieria-transcode-gpu-{name}-{}",
        std::process::id()
    ));
    let mut args: Vec<OsString> = vec![file(input), out.clone().into_os_string()];
    for a in ["--video", "0"].iter().chain(extra) {
        args.push(OsString::from(a));
    }
    let o = options::options(&args).unwrap();
    let summary = transcode(&o).unwrap_or_else(|f| panic!("{name}: {} {}", f.code, f.message));
    (out, summary)
}

#[test]
#[ignore = "needs a GPU that decodes and encodes H.264"]
fn writes_one_mp4_file_of_every_picture() {
    let (out, summary) = run_whole(
        "whole-mp4",
        "h264-pyramid-176x144.mkv",
        &["--codec", "h264", "--qp", "30", "--format", "mp4"],
    );
    assert_eq!((summary.format, summary.pictures), ("mp4", 24));
    let limits = Limits::default();
    let bytes = std::fs::read(&out).unwrap();
    let movie = pieria_mp4::read(&bytes, &limits).unwrap();
    assert!(!movie.fragmented);
    let mut times = Vec::new();
    pieria_mp4::each_sample(&bytes, &movie, &[1], None, &limits, |s| {
        times.push(s.sample.decode_time as i64);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    // The source's times, from its first picture.
    let source = source_times("h264-pyramid-176x144.mkv");
    let want: Vec<i64> = source.iter().map(|t| t - source[0]).collect();
    assert_eq!(times, want);
    let _ = std::fs::remove_file(out);
}

#[test]
#[ignore = "needs a GPU that decodes H.264 and encodes H.265 through VA-API"]
fn writes_matroska_with_the_video_encoded_again() {
    let (out, summary) = run_whole(
        "whole-mkv",
        "h264-pyramid-176x144.mkv",
        &[
            "--codec",
            "h265",
            "--qp",
            "30",
            "--format",
            "mkv",
            "--encoder",
            "vaapi",
        ],
    );
    assert_eq!((summary.format, summary.pictures), ("mkv", 24));
    let limits = Limits::default();
    let written = std::fs::File::open(&out).unwrap();
    let mkv = pieria_mkv::read(&written, &limits).unwrap();
    assert_eq!(mkv.tracks[0].codec_id, "V_MPEGH/ISO/HEVC");
    let mut times = Vec::new();
    pieria_mkv::each_frame(
        &written,
        &mkv,
        &[mkv.tracks[0].number],
        None,
        &limits,
        |f| {
            times.push(f.timestamp);
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    let source: Vec<i64> = source_times("h264-pyramid-176x144.mkv")
        .iter()
        .map(|t| t / 90)
        .collect();
    assert_eq!(times, source);
    let _ = std::fs::remove_file(out);
}

/// Each PES packet's time on packet ID `pid` of every segment, in 90 kHz ticks less the
/// muxer's 1.4 s.
fn ts_times(dir: &std::path::Path, segments: usize, pid: u16) -> Vec<i64> {
    let limits = Limits::default();
    let mut out = Vec::new();
    for n in 0..segments {
        let data = std::fs::read(dir.join(format!("seg{n}.ts"))).unwrap();
        let ts = pieria_ts::read(&data, &limits).unwrap();
        pieria_ts::each_payload(&data, &ts, pid, &limits, |p| {
            out.push(p.pts.unwrap() as i64 - 126_000);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    }
    out
}

#[test]
#[ignore = "needs a GPU that decodes and encodes H.264"]
fn keeps_late_audio_in_its_place_against_the_video() {
    // ffprobe starts both files' video at 0 and their audio at 78.667 ms (MP4: an empty edit)
    // and 79 ms (Matroska): the AAC encoder's first frame comes 1,024 samples (1,920 ticks)
    // before that.
    for (input, audio_at) in [
        ("av-late-audio-176x144.mp4", 7080),
        ("av-late-audio-176x144.mkv", 7110),
    ] {
        let (dir, summary) = run(
            input,
            input,
            "0,500000000",
            &["--codec", "h264", "--qp", "30", "--audio", "1"],
        );
        let video = ts_times(&dir, 2, 0x100);
        let audio = ts_times(&dir, 2, 0x101);
        assert_eq!(video.iter().min(), Some(&0), "{input}");
        assert_eq!(audio[0], audio_at - 1920, "{input}: the audio's start");
        // Packets of whole frames, each frame 1,920 ticks after the one before: no drift.
        for pair in audio.windows(2) {
            let step = pair[1] - pair[0];
            assert!(
                step > 0 && (step % 1920 <= 1 || 1920 - step % 1920 <= 1),
                "{input}: {pair:?}"
            );
        }
        // Every sample of the source's audio (0.917 s) comes out, after the frame of priming.
        let covered = summary.audio_frames as i64 * 1024;
        assert!(
            (44_032 + 1024..44_032 + 2 * 1024).contains(&covered),
            "{input}: {covered}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes VP9 and encodes H.264"]
fn tone_maps_vp9_by_the_containers_transfer() {
    // PQ is said only by the WebM `Colour` element; VP9's headers don't carry a transfer.
    let (out, summary) = run_whole(
        "vp9-pq",
        "vp9-pq-256x144.webm",
        &[
            "--format",
            "mp4",
            "--codec",
            "h264",
            "--qp",
            "30",
            "--tonemap",
            "sdr",
            "--api",
            "vulkan",
            "--encoder",
            "vulkan",
        ],
    );
    assert_eq!((summary.pictures, summary.bit_depth), (4, 8));
    assert_eq!(summary.decode_api, "vulkan");
    let _ = std::fs::remove_file(out);
}

#[test]
#[ignore = "needs an NVIDIA GPU: NVDEC, and Vulkan Video's H.264 encoder"]
fn transcodes_through_nvdec_at_the_files_times() {
    // NVDEC's pictures carry their frames' tags: every picture once, with its file's time,
    // each segment from the first picture at or after its start. VP9's stream has hidden
    // frames in superframes, so pictures aren't frames read in order.
    let starts = [0, 500 * MS];
    for input in ["av1-access-256x144.webm", "vp9-altref-256x144.webm"] {
        let (dir, summary) = run(
            &format!("nvdec-{input}"),
            input,
            "0,500000000",
            &[
                "--codec",
                "h264",
                "--bitrate",
                "500k",
                "--api",
                "nvdec",
                "--encoder",
                "vulkan",
            ],
        );
        assert_eq!(summary.decode_api, "nvdec", "{input}");
        assert_eq!(summary.segments, 2, "{input}");
        check_ts(&dir, input, &starts, 0, false);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU: NVDEC, compute shaders and Vulkan Video's H.264 encoder"]
fn scales_nvdecs_pictures_before_encoding() {
    let input = "vp9-altref-256x144.webm";
    let (dir, summary) = run(
        "nvdec-scaled",
        input,
        "0,500000000",
        &[
            "--codec",
            "h264",
            "--qp",
            "30",
            "--height",
            "108",
            "--api",
            "nvdec",
            "--encoder",
            "vulkan",
        ],
    );
    assert_eq!((summary.width, summary.height), (192, 108));
    assert_eq!(summary.decode_api, "nvdec");
    // Processed pictures keep their times.
    check_ts(&dir, input, &[0, 500 * MS], 0, false);
    let _ = std::fs::remove_dir_all(dir);
}
