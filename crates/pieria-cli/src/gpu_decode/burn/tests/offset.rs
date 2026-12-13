//! `--subtitle-offset`: the time maths, and burn-in with an offset against burn-in without one
//! of the same subtitles moved that much earlier.

use std::cell::RefCell;
use std::ffi::OsString;
use std::rc::Rc;

use pieria_gpu::picture::burn::{Bitmap, Overlays};

use super::super::pictures::tests::display_set;
use super::super::{Burner, Stamps, Timing, shifted, time};
use super::{args, crates};
use crate::gpu_decode::options::seconds_ns;
use crate::gpu_decode::{options, script};
use crate::testing::{Saved, Subtitle, ass_track, matroska, saved};

const S: i64 = 1_000_000_000;

#[test]
fn reads_seconds_to_the_nanosecond() {
    for (text, ns) in [
        ("0", 0),
        ("12", 12 * S),
        ("12.000", 12 * S),
        ("12.25", 12 * S + S / 4),
        ("0.041708333", 41_708_333),
        ("0.000000001", 1),
        ("007.5", 7 * S + S / 2),
        ("9223372036.854775807", i64::MAX),
    ] {
        assert_eq!(seconds_ns(text), Some(ns), "{text}");
    }
    for bad in [
        "",
        "-1",
        "-0",
        "+1",
        "NaN",
        "nan",
        "inf",
        "-inf",
        "1e3",
        "1E3",
        ".5",
        "5.",
        "1.2.3",
        " 1",
        "1 ",
        "1,5",
        "0x10",
        "1.0000000001",
        "\u{0661}",
        // One nanosecond past an i64, and far past it.
        "9223372036.854775808",
        "9223372037",
        "99999999999999999999999",
    ] {
        assert_eq!(seconds_ns(bad), None, "{bad:?}");
    }
}

#[test]
fn reads_the_subtitle_offset_option() {
    let o = options(&args(
        "in.h265 -o out.yuv --subtitles a.ass --subtitle-offset 12.000",
    ));
    assert_eq!(o.unwrap().subtitle_offset_ns, Some(12 * S));
    let o = options(&args("in.h265 -o out.yuv --subtitles a.ass")).unwrap();
    assert_eq!(o.subtitle_offset_ns, None);
    for bad in [
        "in.h265 -o out.yuv --subtitle-offset 12",
        "in.h265 -o out.yuv --subtitles a.ass --subtitle-offset -12",
        "in.h265 -o out.yuv --subtitles a.ass --subtitle-offset NaN",
        "in.h265 -o out.yuv --subtitles a.ass --subtitle-offset inf",
        "in.h265 -o out.yuv --subtitles a.ass --subtitle-offset 1e99",
        "in.h265 -o out.yuv --subtitles a.ass --subtitle-offset 9223372037",
        "in.h265 -o out.yuv --subtitles a.ass --subtitle-offset",
    ] {
        assert_eq!(options(&args(bad)), None, "{bad}");
    }
}

#[test]
fn moves_each_pictures_time_by_the_offset() {
    // Frame-rate timing: picture 3 at 25 fps is 0.12 s, so 12.12 s with 12 s added.
    assert_eq!(shifted(time(3, (1, 25)), 12 * S), 12_120_000_000);
    assert_eq!(shifted(time(0, (1001, 24_000)), 0), 0);
    // IVF's timestamps: the offset is added to the stamp's time, whatever it starts from.
    let stamps = Rc::new(RefCell::new(Stamps {
        tick: (1, 1000),
        pts: vec![5_000, 5_040],
    }));
    let timing = Timing::Stamps(stamps);
    assert_eq!(shifted(timing.of(1).unwrap(), 2 * S), 7_040_000_000);
    // Held at the largest time rather than wrapping.
    assert_eq!(shifted(i64::MAX, 1), i64::MAX);
    assert_eq!(shifted(time(u64::MAX, (u64::MAX, 1)), i64::MAX), i64::MAX);
}

/// `ms` as an ASS time, `h:mm:ss.cc`.
fn ass_time(ms: i64) -> String {
    let cs = ms / 10;
    let (h, m, s) = (cs / 360_000, cs / 6_000 % 60, cs / 100 % 60);
    format!("{h}:{m:02}:{s:02}.{:02}", cs % 100)
}

/// burn.ass's text with its events moved `ms` later (a multiple of 10).
fn later(script: &str, ms: i64) -> String {
    let moved = |time: &str| {
        let parts: Vec<i64> = time.split([':', '.']).map(|p| p.parse().unwrap()).collect();
        ass_time(((parts[0] * 60 + parts[1]) * 60 + parts[2]) * 1000 + parts[3] * 10 + ms)
    };
    let mut out = String::new();
    for line in script.lines() {
        match line.strip_prefix("Dialogue: ") {
            Some(fields) => {
                let f: Vec<&str> = fields.splitn(4, ',').collect();
                out.push_str(&format!(
                    "Dialogue: {},{},{},{}",
                    f[0],
                    moved(f[1]),
                    moved(f[2]),
                    f[3]
                ));
            }
            None => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

fn burn_ass() -> (OsString, String) {
    let path = crates().join("pieria-gpu/tests/files/burn.ass");
    let text = std::fs::read_to_string(&path).unwrap();
    (path.into_os_string(), text)
}

fn fonts_dir() -> String {
    let dir = crates().join("pieria-ass/tests/files/fonts");
    dir.to_str().unwrap().to_owned()
}

/// What `gpu-decode`'s arguments after `IN -o OUT` (no spaces in them) would burn into
/// pictures timed by `timing`: each picture's bitmaps, read through the options as the command
/// reads them.
fn burner(extra: &str, timing: Timing) -> Burner {
    let o = options(&args(&format!("in.h265 -o out.yuv {extra}"))).unwrap();
    Burner::new(script(&o).unwrap().unwrap(), timing)
}

type Drawn = Vec<(i32, i32, u32, u32, u8, Vec<u8>)>;

fn drawn(bitmaps: &[Bitmap]) -> Drawn {
    bitmaps
        .iter()
        .map(|b| (b.x, b.y, b.width, b.height, b.alpha, b.pixels.to_vec()))
        .collect()
}

/// Asserts that `a` and `b` draw the same bitmaps on `pictures` pictures of 640 x 360, and that
/// `shown` of them draw something.
fn same(mut a: Burner, mut b: Burner, pictures: u64, shown: usize, what: &str) {
    let mut showing = 0;
    for index in 0..pictures {
        let (x, y) = (
            a.bitmaps(index, [640, 360]).unwrap(),
            b.bitmaps(index, [640, 360]).unwrap(),
        );
        assert_eq!(drawn(&x), drawn(&y), "{what}, picture {index}");
        showing += usize::from(!x.is_empty());
    }
    assert_eq!(showing, shown, "{what}");
}

/// The offsets tried: Melete's (a whole number of 6 s segments, to the millisecond), and one
/// that isn't a whole number of frames.
const OFFSETS: [(&str, i64); 2] = [("12.000", 12_000), ("754.370", 754_370)];

#[test]
fn burns_a_file_in_with_an_offset_as_the_file_moved_earlier() {
    let (path, script) = burn_ass();
    let path = path.to_str().unwrap().to_owned();
    let fonts = fonts_dir();
    let plain = format!("--subtitles {path} --fonts {fonts}");
    for (offset, ms) in OFFSETS {
        let moved = saved("later.ass", later(&script, ms).as_bytes());
        let moved = moved.to_str().unwrap();
        let with = format!("--subtitles {moved} --fonts {fonts} --subtitle-offset {offset}");
        // Frame-rate timing, pictures a quarter second apart: shown until 3 s.
        let rate = || Timing::Rate((1, 4));
        same(
            burner(&with, rate()),
            burner(&plain, rate()),
            16,
            12,
            offset,
        );
        // IVF's timestamps, unevenly spaced and starting past 0.
        let stamps = || {
            Timing::Stamps(Rc::new(RefCell::new(Stamps {
                tick: (1, 1000),
                pts: vec![500, 540, 1_000, 1_990, 2_000, 2_999, 3_000, 9_000],
            })))
        };
        same(
            burner(&with, stamps()),
            burner(&plain, stamps()),
            8,
            6,
            offset,
        );
    }
}

#[test]
fn burns_a_matroska_text_track_in_with_an_offset_from_its_first_picture() {
    // The track's times count from the video's first picture (0.5 s in the file); with the
    // offset added to each picture's time, a track moved that much later draws as the file.
    let (path, script) = burn_ass();
    let path = path.to_str().unwrap().to_owned();
    let fonts = fonts_dir();
    let plain = format!("--subtitles {path} --fonts {fonts}");
    for (offset, ms) in OFFSETS {
        let mkv = matroska(Some(500), &ass_track("S_TEXT/ASS", &script, 500 + ms), &[]);
        let mkv = saved("later.mkv", &mkv);
        let mkv = mkv.to_str().unwrap();
        let with = format!("--subtitles {mkv} --fonts {fonts} --subtitle-offset {offset}");
        let rate = || Timing::Rate((1, 4));
        same(
            burner(&with, rate()),
            burner(&plain, rate()),
            16,
            12,
            offset,
        );
    }
}

/// A Matroska file whose video starts at 0.5 s, with a PGS track showing a picture from
/// `at_ms` for a second, then from `at_ms` + 3 s until cleared a second later.
fn pgs(at_ms: i64) -> Saved {
    let track = Subtitle {
        codec_id: "S_HDMV/PGS",
        private: Vec::new(),
        default_duration_ns: None,
        blocks: vec![
            (at_ms, Some(1_000), display_set(true)),
            (at_ms + 3_000, None, display_set(true)),
            (at_ms + 4_000, None, display_set(false)),
        ],
    };
    saved("pgs.mkv", &matroska(Some(500), &track, &[]))
}

#[test]
fn burns_a_picture_track_in_with_an_offset_as_the_track_moved_earlier() {
    let plain = pgs(1_500);
    let plain = format!("--subtitles {}", plain.to_str().unwrap());
    for (offset, ms) in OFFSETS {
        let moved = pgs(1_500 + ms);
        let with = format!(
            "--subtitles {} --subtitle-offset {offset}",
            moved.to_str().unwrap()
        );
        // Shown from 1 s to 2 s and from 4 s to 5 s of the pictures' timeline.
        let rate = || Timing::Rate((1, 4));
        same(burner(&with, rate()), burner(&plain, rate()), 24, 8, offset);
    }
}

/// `pieria gpu-decode` on `pieria-gpu`'s 10-bit H.265 test stream with `extra` arguments: the
/// pictures written.
fn gpu_decode(name: &str, extra: &[&str]) -> Vec<u8> {
    let input = crates().join("pieria-gpu/tests/files/hevc-main10-176x144.h265");
    let output = std::env::temp_dir().join(format!("pieria-offset-{}-{name}", std::process::id()));
    let mut args = vec![
        input.into_os_string(),
        "-o".into(),
        output.clone().into_os_string(),
    ];
    args.extend(extra.iter().map(OsString::from));
    let options = options(&args).unwrap();
    let decoded = crate::gpu_decode::decode(&options);
    let pictures = std::fs::read(&output);
    let _ = std::fs::remove_file(&output);
    decoded.unwrap();
    pictures.unwrap()
}

#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265"]
fn burns_the_same_pictures_in_with_an_offset_as_with_the_subtitles_moved() {
    let (path, script) = burn_ass();
    let fonts = fonts_dir();
    let path = path.to_str().unwrap();
    let plain = gpu_decode("plain.yuv", &["--subtitles", path, "--fonts", &fonts]);
    let (offset, ms) = OFFSETS[1];
    let moved = saved("gpu-later.ass", later(&script, ms).as_bytes());
    let with = [
        "--subtitles",
        moved.to_str().unwrap(),
        "--fonts",
        &fonts,
        "--subtitle-offset",
        offset,
    ];
    assert!(gpu_decode("moved.yuv", &with) == plain, "a text file");
    let mkv = matroska(Some(500), &ass_track("S_TEXT/ASS", &script, 500 + ms), &[]);
    let mkv = saved("gpu-later.mkv", &mkv);
    let with = [
        "--subtitles",
        mkv.to_str().unwrap(),
        "--fonts",
        &fonts,
        "--subtitle-offset",
        offset,
    ];
    assert!(gpu_decode("track.yuv", &with) == plain, "a Matroska track");
    // Without the offset, the moved subtitles don't show while the stream lasts.
    let unmoved = ["--subtitles", moved.to_str().unwrap(), "--fonts", &fonts];
    assert!(gpu_decode("unmoved.yuv", &unmoved) != plain);
    // A PGS track showing from the stream's first picture (0.5 s in the file): the stream's
    // ten pictures last 0.42 s.
    let (moved, unmoved) = (pgs(500 + ms), pgs(500));
    let with = [
        "--subtitles",
        moved.to_str().unwrap(),
        "--subtitle-offset",
        offset,
    ];
    let without = gpu_decode("pgs.yuv", &["--subtitles", unmoved.to_str().unwrap()]);
    assert!(
        gpu_decode("pgs-moved.yuv", &with) == without,
        "a picture track"
    );
    let none = gpu_decode("none.yuv", &["--subtitles", moved.to_str().unwrap()]);
    assert!(none != without, "the picture burned in");
}
