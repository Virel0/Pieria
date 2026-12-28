//! Describes the ASF test files `pieria-asf`'s `tests/files/make.sh` made with ffmpeg, and checks
//! each field against what ffprobe reports for the same file: `expected-probe.txt` beside them,
//! or the note beside each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

mod common;

use std::collections::BTreeMap;

use common::{audio, report, video};
use pieria_core::Limits;
use pieria_probe::{Codec, Container, Details, keyframes, probe};

/// One line of expected-probe.txt, or the lines of a file's format: its keys' values, those
/// ffprobe leaves out aside.
type Fields = BTreeMap<String, String>;

fn path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-asf/tests/files")
        .join(name)
}

fn fields<'a>(pairs: impl Iterator<Item = &'a str>) -> Fields {
    pairs
        .filter_map(|p| p.split_once('='))
        .filter(|(_, value)| *value != "N/A" && *value != "0/0")
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

/// Each file's name, its format's fields and its streams'.
fn expected() -> Vec<(String, Fields, Vec<Fields>)> {
    let all = std::fs::read_to_string(path("expected-probe.txt")).unwrap();
    all.split("file ")
        .skip(1)
        .map(|part| {
            let (name, rest) = part.split_once('\n').unwrap();
            let (streams, format): (Vec<&str>, Vec<&str>) =
                rest.lines().partition(|l| l.starts_with("index="));
            let streams = streams.iter().map(|l| fields(l.split('|'))).collect();
            (name.to_owned(), fields(format.into_iter()), streams)
        })
        .collect()
}

/// Seconds as ffprobe writes them, in nanoseconds.
fn ns(fields: &Fields, key: &str) -> Option<i64> {
    let value: f64 = fields.get(key)?.parse().unwrap();
    Some((value * 1e6).round() as i64 * 1000)
}

fn number(fields: &Fields, key: &str) -> Option<u64> {
    fields.get(key).map(|v| v.parse().unwrap())
}

/// A pair of numbers with `/` or `:` between them.
fn pair(fields: &Fields, key: &str) -> Option<(u64, u64)> {
    let (a, b) = fields.get(key)?.split_once(['/', ':']).unwrap();
    Some((a.parse().unwrap(), b.parse().unwrap()))
}

fn codec(name: &str) -> Codec {
    match name {
        "h264" => Codec::H264,
        "vc1" | "wmv3" => Codec::Vc1,
        "aac" => Codec::Aac,
        "ac3" => Codec::Ac3,
        "mp3" => Codec::Mp3,
        "pcm_s16le" => Codec::Pcm,
        "wmv1" => Codec::Other("WMV1".to_owned()),
        "wmv2" => Codec::Other("WMV2".to_owned()),
        "msmpeg4v3" => Codec::Other("MP43".to_owned()),
        "mjpeg" => Codec::Other("MJPG".to_owned()),
        "wmav1" => Codec::Other("0x0160".to_owned()),
        "wmav2" => Codec::Other("0x0161".to_owned()),
        other => panic!("{other}"),
    }
}

#[test]
fn every_file_is_described_as_ffprobe_describes_it() {
    let files = expected();
    assert_eq!(files.len(), 11);
    for (name, format, streams) in files {
        let r = report("pieria-asf", &name);
        assert_eq!(r.container, Container::Asf);
        assert_eq!(r.start_ns, ns(&format, "start_time"), "{name}");
        let duration = r.duration_ns.map(|d| i64::try_from(d).unwrap());
        assert_eq!(duration, ns(&format, "duration"), "{name}");
        assert_eq!(r.bit_rate, number(&format, "bit_rate"), "{name}");
        assert_eq!(r.streams.len(), streams.len(), "{name}");
        for (s, f) in r.streams.iter().zip(&streams) {
            let place = format!("{name} stream {}", s.index);
            assert_eq!(s.codec, codec(&f["codec_name"]), "{place}");
            assert_eq!(s.bit_rate, number(f, "bit_rate"), "{place}");
            let duration = s.duration_ns.map(|d| i64::try_from(d).unwrap());
            assert_eq!(duration, ns(f, "duration"), "{place}");
            match &s.details {
                Details::Video(v) => {
                    let size = (Some(v.width.into()), Some(v.height.into()));
                    assert_eq!(size, (number(f, "width"), number(f, "height")), "{place}");
                    let aspect = v.sample_aspect_ratio.map(|(x, y)| (x.into(), y.into()));
                    assert_eq!(aspect, pair(f, "sample_aspect_ratio"), "{place}");
                    assert_eq!(v.frame_rate, pair(f, "r_frame_rate"), "{place}");
                    // ffprobe gives none for a few frames of Motion JPEG or for VC-1's Advanced
                    // profile, whose frames come as steadily.
                    let average = pair(f, "avg_frame_rate").or(v.frame_rate);
                    assert_eq!(v.average_frame_rate, average, "{place}");
                }
                Details::Audio(a) => {
                    let rate = a.sample_rate.map(u64::from);
                    assert_eq!(rate, number(f, "sample_rate"), "{place}");
                    let channels = a.channels.map(u64::from);
                    assert_eq!(channels, number(f, "channels"), "{place}");
                }
                other => panic!("{place}: {other:?}"),
            }
        }
    }
}

#[test]
fn h264_is_described_by_its_parameter_sets_in_either_layout() {
    for name in ["h264-aac.wmv", "h264-from-mp4.wmv"] {
        // ffprobe: High, level 10, has_b_frames 2, yuv420p, progressive
        let r = report("pieria-asf", name);
        let v = video(&r, 0);
        assert_eq!(
            (v.profile_name, v.level, v.reorder_frames, v.interlaced),
            (Some("High"), Some(10), Some(2), Some(false)),
            "{name}"
        );
    }
}

#[test]
fn vc1_is_described_by_its_setup_data() {
    // ffprobe: wmv3 Main; vc1 Advanced, level 1
    let r = report("pieria-asf", "vc1-main.wmv");
    assert_eq!(video(&r, 0).profile_name, Some("Main"));
    let r = report("pieria-asf", "vc1-advanced.wmv");
    let v = video(&r, 0);
    assert_eq!((v.profile_name, v.level), (Some("Advanced"), Some(1)));
}

#[test]
fn languages_are_as_the_file_spells_them() {
    // ffprobe: eng, ger
    let r = report("pieria-asf", "wmv1-mp3-ac3.wmv");
    let languages: Vec<_> = r.streams.iter().map(|s| s.language.as_deref()).collect();
    assert_eq!(languages, [None, Some("en"), Some("de")]);
    assert_eq!(
        r.streams.iter().map(|s| s.id).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(audio(&r, 2).channels, Some(1));
}

#[test]
fn tags_and_chapters_are_ffprobes() {
    let r = report("pieria-asf", "wmv2-wmav2.wmv");
    // ffprobe: these, and encoder
    let expected = [
        ("album", "An album"),
        ("artist", "Someone"),
        ("comment", "Made for a test"),
        ("composer", "Someone else"),
        ("copyright", "Nobody"),
        ("custom", "As it is"),
        ("genre", "Test"),
        ("title", "Test pictures"),
        ("track", "3"),
    ];
    let tags: Vec<_> = r
        .tags
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    assert_eq!(tags, expected);
    // ffprobe: 0 to 0.5 One, 0.5 to 1.302 Zweites Stück
    let chapters: Vec<_> = r
        .chapters
        .iter()
        .map(|c| (c.start_ns, c.end_ns, c.title.as_deref()))
        .collect();
    let expected = [
        (0, Some(500_000_000), Some("One")),
        (500_000_000, Some(1_302_000_000), Some("Zweites Stück")),
    ];
    assert_eq!(chapters, expected);
}

#[test]
fn keyframes_give_both_their_times() {
    let file = std::fs::File::open(path("h264-aac.wmv")).unwrap();
    let list = keyframes(&file, &Limits::default(), None).unwrap();
    let ms = |ns: i64| ns / 1_000_000;
    let times: Vec<_> = list
        .keyframes
        .iter()
        .map(|k| (ms(k.pts_ns), k.dts_ns.map(ms)))
        .collect();
    // ffprobe: packets' dts 0, 320, 640; frames' times 80, 400, 720
    assert_eq!(times, [(80, Some(0)), (400, Some(320)), (720, Some(640))]);
    let sound = std::fs::File::open(path("mp3.wma")).unwrap();
    assert!(keyframes(&sound, &Limits::default(), None).is_err());
}

#[test]
fn a_header_that_isnt_whole_is_refused() {
    let whole = std::fs::read(path("mp3.wma")).unwrap();
    assert!(probe(&whole[..200], &Limits::default()).is_err());
    let mut other = whole;
    other[5] ^= 1;
    assert!(probe(other.as_slice(), &Limits::default()).is_err());
}
