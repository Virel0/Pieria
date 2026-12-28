//! Program streams as sources: MPEG-2's pictures and times, sound that stays at its own time, and
//! what is refused.

use std::path::Path;

use super::lost_audio::{ac3, frames};
use super::*;
use crate::gpu_decode::container::tests::crcs;
use crate::testing::{crates, saved};

fn files() -> std::path::PathBuf {
    crates().join("pieria-cli/tests/files")
}

/// `ticks` in the five bytes a PES header holds a time in, after the four bits `mark`.
fn time_field(mark: u8, ticks: i64) -> [u8; 5] {
    [
        mark << 4 | ((ticks >> 30) as u8 & 7) << 1 | 1,
        (ticks >> 22) as u8,
        ((ticks >> 15) as u8) << 1 | 1,
        (ticks >> 7) as u8,
        (ticks as u8) << 1 | 1,
    ]
}

/// A pack of one packet of the stream `id`, its clock at `clock` ticks and its data shown at `pts`.
fn pack(clock: i64, id: u8, pts: Option<i64>, data: &[u8]) -> Vec<u8> {
    let clock = clock as u64 % (1 << 33);
    let bits = 1 << 46
        | (clock >> 30) << 43
        | 1 << 42
        | (clock >> 15 & 0x7FFF) << 27
        | 1 << 26
        | (clock & 0x7FFF) << 11
        | 1 << 10
        | 1;
    let mut out = vec![0, 0, 1, 0xBA];
    out.extend_from_slice(&u64::to_be_bytes(bits)[2..]);
    out.extend_from_slice(&[1, 0x89, 0xC3, 0xF8, 0, 0, 1, id]);
    let mut header = vec![0x80, 0, 0];
    if let Some(pts) = pts {
        header = vec![0x80, 0x80, 5];
        header.extend_from_slice(&time_field(2, pts));
    }
    out.extend_from_slice(&((header.len() + data.len()) as u16).to_be_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(data);
    out
}

/// The frames of the video track of the Matroska test file `name`, with their times in ticks.
fn stored(name: &str) -> Vec<(i64, Vec<u8>)> {
    let limits = Limits::default();
    let source = std::fs::File::open(files().join(name)).unwrap();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let mut frames = Vec::new();
    pieria_mkv::each_frame(&source, &mkv, &[1], None, &limits, |f| {
        frames.push((f.timestamp * 90, f.data));
        Ok(std::ops::ControlFlow::Continue(()))
    })
    .unwrap();
    frames
}

/// A program stream of `packs` in the order of their clocks.
pub(in crate::transcode) fn file(mut packs: Vec<(i64, Vec<u8>)>) -> Vec<u8> {
    packs.sort_by_key(|p| p.0);
    packs.into_iter().flat_map(|p| p.1).collect()
}

/// `seconds` of the committed MPEG-2 stream over and over from `first` ticks on, cut into packets of
/// 900 bytes, a pack each, every third frame without a time.
pub(in crate::transcode) fn long(seconds: i64, first: i64) -> Vec<(i64, Vec<u8>)> {
    let one = stored("mpeg2-open-gop-176x144.mkv");
    let mut out = Vec::new();
    for second in 0..seconds {
        for (n, (time, data)) in one.iter().enumerate() {
            let clock = first + second * 90_000 + n as i64 * 3750;
            // To the exact 24th of a second.
            let time = first + second * 90_000 + (time + 1875) / 3750 * 3750 + 9000;
            for (part, data) in data.chunks(900).enumerate() {
                let stated = (part == 0 && n % 3 != 2).then_some(time);
                out.push((clock, pack(clock, 0xE0, stated, data)));
            }
        }
    }
    out
}

/// AC-3 frames of 48 ms, `count` of them from `from_ticks` on, cut into DVD's packets of 700 bytes, each
/// saying where the first frame that starts in it does, and its time; without those `lost`.
pub(in crate::transcode) fn sound(
    count: usize,
    lost: std::ops::Range<usize>,
    from_ticks: i64,
) -> Vec<(i64, Vec<u8>)> {
    let frames = ac3();
    let mut bytes = Vec::new();
    let mut starts = Vec::new();
    for n in 0..count {
        starts.push(bytes.len());
        bytes.extend_from_slice(&frames[n % frames.len()]);
    }
    let mut out = Vec::new();
    for (n, data) in bytes.chunks(700).enumerate() {
        let from = n * 700;
        let own = |&s: &usize| (from..from + data.len()).contains(&s);
        let first = starts.iter().position(own);
        let at = first.map_or(0, |n| starts[n] - from + 1) as u16;
        let many = starts.iter().filter(|s| own(s)).count() as u8;
        let time = first.map(|n| from_ticks + 9000 + n as i64 * 4320);
        let clock = from_ticks + (from * count / bytes.len()) as i64 * 4320;
        if !lost.contains(&n) {
            let head = [0x80, many, (at >> 8) as u8, at as u8];
            let data = [&head[..], data].concat();
            out.push((clock, pack(clock, 0xBD, time, &data)));
        }
    }
    out
}

/// Runs `transcode` on `path` with `extra` and gives why it's refused, nothing written.
fn refused(path: &std::ffi::OsStr, extra: &str) -> String {
    let out = std::env::temp_dir().join(format!("pieria-program-{}", std::process::id()));
    let args: Vec<OsString> = [path.to_owned(), out.clone().into()]
        .into_iter()
        .chain("--video 0 --codec h264".split(' ').map(OsString::from))
        .chain(extra.split(' ').map(OsString::from))
        .collect();
    let refused = transcode(&options::options(&args).unwrap()).unwrap_err();
    assert_eq!(refused.code, 4, "{}", refused.message);
    assert!(!out.exists(), "{}", refused.message);
    refused.message
}

#[test]
fn decodes_mpeg2_as_ffmpeg_does_at_the_files_times() {
    let path = files().join("mpeg2-open-gop-176x144.vob");
    let (got, _, ended) = decoded_on_the_processor(&path);
    assert_eq!(ended, Ok(24));
    let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
    assert_eq!(frames, crcs(&files().join("mpeg2-open-gop-176x144.crc")));
    for (n, t) in (0..).zip(&times) {
        // ffprobe: 0.541 s, 48,690 ticks.
        let want = 541_000_000 + n * 1_000_000_000 / 24;
        assert!((t - want).abs() <= 1_000_000, "{n}: {t}");
    }
}

#[test]
fn decodes_mpeg1_as_ffmpeg_does_at_the_files_times() {
    let path = crates().join("pieria-ts/tests/files/mpeg1-video.mpg");
    let (got, _, ended) = decoded_on_the_processor(&path);
    assert_eq!(ended, Ok(60));
    let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
    assert_eq!(frames, crcs(&files().join("mpeg1-video.crc")));
    // ffprobe: 0.54 s, and 25 pictures a second.
    let want: Vec<i64> = (0..60).map(|n| 540_000_000 + n * 40_000_000).collect();
    assert_eq!(times, want);
}

#[test]
fn a_later_run_starts_at_a_keyframe_and_leaves_its_leading_pictures_out() {
    // Its clock wraps after ten seconds.
    let file = saved("program-long.vob", &file(long(20, (1 << 33) - 900_000)));
    let path = Path::new(&*file);
    let (full, _, ended) = decoded_on_the_processor(path);
    assert_eq!(ended, Ok(480));
    for pair in full.windows(2) {
        let step = pair[1].0 - pair[0].0;
        assert!((step - 41_666_667).abs() <= 1, "{step}");
    }
    for n in [3, 200, 240, 254, 255, 470] {
        // Pictures 0, 9, 15 and 21 of each 24 are I-pictures, as `mpeg2`'s tests have them.
        let key = [0, 9, 15, 21].iter().rev().find(|k| **k <= n % 24);
        let (later, _, ended) = decoded_from(path, Some(full[n].0));
        assert!(ended.is_ok(), "from picture {n}: {ended:?}");
        assert_eq!(later, full[n / 24 * 24 + key.unwrap()..], "from {n}");
    }
}

#[test]
fn a_clock_that_starts_again_is_refused_whichever_segment_a_run_starts_at() {
    let one = std::fs::read(crates().join("pieria-ts/tests/files/ps-ac3.vob")).unwrap();
    let joined = saved("program-joined.vob", &[&one[..], &one].concat());
    for run in ["--starts 0", "--starts 0,1000000000 --from 1"] {
        let why = refused(&joined, run);
        assert!(why.contains("jumps back"), "{run}: {why}");
    }
    // A third of a second back, which the reader's timeline takes for a slip, stops the run where
    // it's seen.
    let near = [file(long(2, 90_000)), file(long(2, 240_000))].concat();
    let near = saved("program-slipped.vob", &near);
    let (got, _, ended) = decoded_on_the_processor(Path::new(&*near));
    let (code, message) = ended.unwrap_err();
    assert_eq!(code, 4);
    assert!(message.contains("jumps back"), "{message}");
    assert!(got.windows(2).all(|p| p[0].0 < p[1].0));
}

#[test]
fn a_lost_pack_costs_a_picture_or_two_and_no_later_ones_time() {
    let whole = saved("program-unlost.vob", &file(long(4, 0)));
    let (whole, _, _) = decoded_on_the_processor(Path::new(&*whole));
    let last = |got: &[(i64, u32)]| got.last().map(|g| g.0);
    // The pack each picture of the second second starts in: I-, P- and B-pictures.
    for n in 24..48 {
        let mut packs = long(4, 0);
        let clock = n * 3750;
        let first = packs.iter().position(|p| p.0 == clock).unwrap();
        packs.remove(first);
        let lost = saved(&format!("program-lost-{n}.vob"), &file(packs));
        let (got, _, ended) = decoded_on_the_processor(Path::new(&*lost));
        assert!(ended.is_ok(), "{n}: {ended:?}");
        assert!(got.len() + 3 >= whole.len(), "{n}: {}", got.len());
        assert!(got.windows(2).all(|p| p[0].0 < p[1].0), "{n}");
        assert_eq!(last(&got), last(&whole), "{n}");
        // Two seconds on, every picture is at its own time again.
        assert_eq!(got[got.len() - 24..], whole[72..], "{n}");
    }
}

#[test]
fn what_isnt_mpeg_video_or_would_be_copied_is_refused_before_anything_is_written() {
    let folder = crates().join("pieria-ts/tests/files");
    // Sound alone.
    let why = refused(folder.join("mpeg1-system.mpg").as_os_str(), "--starts 0");
    assert!(why.contains("other than"), "{why}");
    // H.264's units with their start codes, the parameter sets before the first.
    let h264 = std::fs::read(files().join("h264-pyramid-176x144.h264")).unwrap();
    let h264: Vec<u8> = (0..)
        .zip(h264.chunks(1000))
        .flat_map(|(n, d)| pack(n * 3600, 0xE0, Some(9000 + n * 3600), d))
        .collect();
    let h264 = saved("program-h264.vob", &h264);
    let why = refused(&h264, "--starts 0");
    assert!(why.contains("from a program stream"), "{why}");
    let copied = "--starts 0 --audio 1 --audio-codec copy";
    let why = refused(folder.join("ps-ac3.vob").as_os_str(), copied);
    assert!(why.contains("from a program stream"), "{why}");
}

#[test]
fn each_picture_is_told_with_its_shape_in_the_source() {
    // 16:9 in place of square pixels: the aspect code of the sequence headers, four bits after
    // the start code and size.
    let mut wide = std::fs::read(files().join("mpeg2-open-gop-176x144.vob")).unwrap();
    for at in 0..wide.len() - 8 {
        if wide[at..].starts_with(&[0, 0, 1, 0xB3]) {
            wide[at + 7] = wide[at + 7] & 0x0F | 0x30;
        }
    }
    let wide = saved("program-wide.vob", &wide);
    let shapes = std::cell::RefCell::new(Vec::new());
    let seen = |shape| shapes.borrow_mut().push(shape);
    let (_, _, ended) = decoded_seeing(Path::new(&*wide), None, Some(&seen));
    assert_eq!(ended, Ok(24));
    assert_eq!(shapes.into_inner(), [Some(([176, 144], [16, 11])); 24]);
}

#[test]
fn the_audio_starts_at_its_own_first_time() {
    let source = std::fs::File::open(crates().join("pieria-ts/tests/files/ps-wrap.vob")).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let read = Read::open(&source, &report.container, &limits).unwrap();
    let args = "in out --video 0 --starts 0 --codec h264 --audio 1";
    let args: Vec<OsString> = args.split(' ').map(OsString::from).collect();
    let o = options::options(&args).unwrap();
    let zero = audio_zero(&source, &read.file(), &report, &o).unwrap();
    let first = report.streams[1].id;
    let ps = pieria_ts::ps::read(&source, &limits).unwrap();
    let stream = ps.streams.iter().find(|s| u64::from(s.id) == first);
    let pts = stream.unwrap().first_pts.unwrap();
    // Started less than a minute before the clock wraps, the file's times are below zero.
    assert!(pts < 0);
    assert!((i128::from(zero) - i128::from(pts) * 100_000 / 9).abs() <= 1);
}

#[test]
fn sound_after_lost_packets_stays_at_its_own_time() {
    let full = saved("program-whole.vob", &file(sound(200, 0..0, 0)));
    let holed = saved("program-holed.vob", &file(sound(200, 25..50, 0)));
    let paths = [&full, &holed].map(|p| Path::new(&**p));
    let starts = [0, 2_500_000_000, 5_000_000_000];
    for codec in ["aac", "flac", "alac"] {
        let [full, holed] = paths.map(|p| frames(p, codec, (&starts, 0)));
        // As many frames, the last shown at the same time and lasting as long.
        let end = |f: &[audio::AudioFrame]| f.last().map(|f| (f.samples, f.lasts));
        assert_eq!(end(&holed), end(&full), "{codec}");
        assert_eq!(holed.len(), full.len(), "{codec}");
        assert!(holed.iter().zip(&full).any(|(h, f)| h.data != f.data));
        if codec == "alac" {
            // Silence in the hole, the same sound after it.
            assert_eq!(holed[60..], full[60..]);
        }
        for (path, full) in paths.iter().zip([&full, &holed]) {
            for from in [1, 2] {
                let later = frames(path, codec, (&starts, from));
                assert!(!later.is_empty(), "{codec}, from {from}");
                assert!(full.ends_with(&later), "{codec}, from {from}");
            }
        }
    }
}

#[test]
fn silence_fills_a_hole_beside_video_that_starts_late_on_the_clock() {
    let made = |lost| {
        let start = 100 * 90_000;
        file([sound(100, lost, start), long(5, start)].concat())
    };
    let full = saved("program-late.vob", &made(0..0));
    let holed = saved("program-late-holed.vob", &made(10..40));
    let [full, holed] = [&full, &holed].map(|p| frames(Path::new(&**p), "alac", (&[0], 0)));
    assert_eq!(holed.len(), full.len());
    assert_eq!(holed[30..], full[30..]);
}
