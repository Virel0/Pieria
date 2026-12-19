//! Attachments and pictures through the probe's report, numbered as ffprobe numbers streams and
//! marked as its `attached_pic` streams, checked against what ffprobe listed of the same
//! committed files (`cover-ffprobe.txt`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;

#[allow(
    dead_code,
    reason = "attachments need neither common::video nor common::audio"
)]
mod common;

use common::report;

/// One of ffprobe's streams: index, kind, attached_pic, media type, file name, size.
type Listed = (usize, String, bool, String, String, u64);

/// ffprobe's streams for each file named in `cover-ffprobe.txt`.
fn reference() -> BTreeMap<String, Vec<Listed>> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/cover-ffprobe.txt");
    let mut out: BTreeMap<String, Vec<Listed>> = BTreeMap::new();
    let mut file = String::new();
    for line in std::fs::read_to_string(path).unwrap().lines() {
        match line.split(',').collect::<Vec<_>>()[..] {
            [index, kind, pic, media_type, name, size] => {
                out.entry(file.clone()).or_default().push((
                    index.parse().unwrap(),
                    kind.to_owned(),
                    pic == "1",
                    media_type.to_owned(),
                    name.to_owned(),
                    size.parse().unwrap(),
                ));
            }
            _ => file = line.to_owned(),
        }
    }
    out
}

#[test]
fn numbers_and_marks_attachments_and_pictures_as_ffprobe_does() {
    let reference = reference();
    for name in [
        "cover.mka",
        "cover.flac",
        "cover.mp3",
        "cover-v23.mp3",
        "cover.m4a",
    ] {
        let r = report("pieria-probe", name);
        let listed = &reference[name];
        // ffprobe's streams are the report's streams, then its attachments and pictures.
        let others: Vec<&Listed> = listed.iter().filter(|l| l.0 >= r.streams.len()).collect();
        assert_eq!(
            r.streams.len() + r.attachments.len(),
            listed.len(),
            "{name}"
        );
        for (a, l) in r.attachments.iter().zip(others) {
            assert_eq!(a.index, l.0, "{name}");
            assert_eq!(a.attached_pic, l.2, "{name}");
            assert_eq!(a.attached_pic, l.1 == "video", "{name}");
            assert_eq!(a.size, l.5, "{name}");
            // Matroska gives media types and file names; ffprobe gives a music file's
            // picture none, and Pieria the picture's own type.
            if name.ends_with(".mka") {
                assert_eq!((&a.media_type, &a.name), (&l.3, &l.4), "{name}");
            } else {
                assert!(a.media_type.starts_with("image/"), "{name}");
            }
        }
    }
}

#[test]
fn keeps_cover_art_out_of_the_streams() {
    for name in ["cover.flac", "cover.mp3", "cover.m4a", "cover.mka"] {
        let r = report("pieria-probe", name);
        assert!(
            r.streams
                .iter()
                .all(|s| !matches!(s.details, pieria_probe::Details::Video(_))),
            "{name}"
        );
    }
    let r = report("pieria-probe", "cover.mka");
    let fonts: Vec<_> = r.attachments.iter().filter(|a| !a.attached_pic).collect();
    assert_eq!(fonts.len(), 1);
    assert_eq!((fonts[0].index, fonts[0].name.as_str()), (2, "font.ttf"));
    let r = report("pieria-probe", "cover.flac");
    assert_eq!(r.attachments[0].media_type, "image/jpeg");
    assert_eq!(r.attachments[0].name, "Front");
    let r = report("pieria-probe", "cover-v23.mp3");
    assert_eq!(r.attachments[0].media_type, "image/png");
}
