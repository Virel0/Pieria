//! HDR10+ dynamic metadata, told apart from plain HDR10 and checked against the frames ffprobe
//! shows it on for the same committed files (`hdr10plus-ffprobe.txt`): HEVC SEI messages in
//! Matroska, MP4 and a transport stream, an AV1 metadata OBU, VP9's Matroska block additions
//! with and without their mapping, and an H.264 SEI message.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

#[allow(dead_code, reason = "these files' audio isn't looked at")]
mod common;

use common::{report, video};
use pieria_probe::Hdr;

/// Where ffprobe shows no HDR10+ though the stream carries it: an H.264 SEI message, which
/// ffprobe's H.264 reading doesn't turn into side data, as its HEVC reading does.
const NOT_SHOWN: &[&str] = &["hdr10plus-h264.mkv"];

#[test]
fn tells_hdr10_plus_where_ffprobe_shows_it() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/hdr10plus-ffprobe.txt"),
    )
    .unwrap();
    let mut checked = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let (path, shown) = (fields[0], fields[1].parse::<u32>().unwrap() > 0);
        let r = match path.split_once("/tests/files/") {
            Some((crate_name, name)) => report(crate_name, name),
            None => report("pieria-probe", path),
        };
        let want = shown || NOT_SHOWN.contains(&path);
        assert_eq!(video(&r, 0).hdr10_plus, want, "{path}");
        checked += 1;
    }
    assert_eq!(checked, 8);
}

#[test]
fn keeps_hdr10_plus_apart_from_plain_hdr10() {
    for (crate_name, name, plus) in [
        ("pieria-probe", "hdr10plus.mkv", true),
        ("pieria-probe", "hdr10plus.mp4", true),
        ("pieria-probe", "hdr10plus.ts", true),
        ("pieria-mkv", "hevc-hdr10.mkv", false),
    ] {
        let r = report(crate_name, name);
        let v = video(&r, 0);
        assert_eq!((v.hdr, v.hdr10_plus), (Some(Hdr::Pq), plus), "{name}");
    }
}

#[test]
fn tells_hdr10_plus_in_avi_from_its_first_frame() {
    // HEVC after start codes in AVI, whose every frame ffprobe shows HDR10+ on.
    let r = report("pieria-probe", "hdr10plus.avi");
    let v = video(&r, 0);
    assert_eq!((v.hdr, v.hdr10_plus), (Some(Hdr::Pq), true));
}
