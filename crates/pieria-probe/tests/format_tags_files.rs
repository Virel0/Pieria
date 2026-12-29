//! Reads the tags of the audiobook files `tests/files/make.sh` made through the probe's report,
//! and checks them against what ffprobe read of the same files (`book-ffprobe.txt`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;

#[allow(
    dead_code,
    reason = "tags need neither common::video nor common::audio"
)]
mod common;

use common::report;

/// What ffprobe reports that isn't a tag of the file: the encoder that wrote it, and an MP4
/// file's brands.
const NOT_TAGS: [&str; 4] = [
    "encoder",
    "major_brand",
    "minor_version",
    "compatible_brands",
];

/// ffprobe's tags for each file named in `book-ffprobe.txt`, names in lower case, a later
/// one taking the place of an earlier one.
fn reference() -> BTreeMap<String, BTreeMap<String, String>> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/book-ffprobe.txt");
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut file = String::new();
    for line in std::fs::read_to_string(path).unwrap().lines() {
        match line.split_once('=') {
            Some((name, value)) => {
                let name = name.to_lowercase();
                if !NOT_TAGS.contains(&name.as_str()) {
                    out.entry(file.clone())
                        .or_default()
                        .insert(name, value.to_owned());
                }
            }
            None => file = line.to_owned(),
        }
    }
    out
}

#[test]
fn gives_the_tags_ffprobe_gives_in_every_container() {
    let reference = reference();
    for name in [
        "book.flac",
        "book.mp3",
        "book.m4a",
        "book.opus",
        "book.ogg",
        "book.mka",
        "book.webm",
        "book-tags.mka",
    ] {
        let report = report("pieria-probe", name);
        assert_eq!(report.tags, reference[name], "{name}");
    }
}

#[test]
fn names_an_audiobooks_tags_in_lower_case() {
    for name in [
        "book.flac",
        "book.mp3",
        "book.opus",
        "book.ogg",
        "book.mka",
        "book.webm",
    ] {
        let tags = report("pieria-probe", name).tags;
        assert_eq!(tags["title"], "Book Title", "{name}");
        assert_eq!(tags["album"], "Book Album", "{name}");
        assert_eq!(tags["artist"], "Book Author", "{name}");
        assert_eq!(tags["album_artist"], "Book Artist", "{name}");
        assert_eq!(tags["composer"], "Book Composer", "{name}");
        assert_eq!(tags["narrator"], "Book Narrator", "{name}");
    }
    // MP4 has no narrator item that ffmpeg reads, so ffprobe gives none, and nor does Pieria.
    let tags = report("pieria-probe", "book.m4a").tags;
    assert_eq!(tags["album_artist"], "Book Artist");
    assert!(!tags.contains_key("narrator"));
}

#[test]
fn names_matroska_tags_as_ffmpeg_does() {
    let tags = report("pieria-probe", "book-tags.mka").tags;
    // The tags' title takes the segment's place; a later artist the earlier one's.
    assert_eq!(tags["title"], "Album Title");
    assert_eq!(tags["artist"], "Book Author");
    assert_eq!(tags["summary-fre"], "Résumé");
    assert_eq!(tags["album/sort_with"], "Album, Book");
    assert_eq!(tags["track"], "4");
    assert_eq!(tags["performer"], "A Reader");
    // The encoder isn't a tag, and a track's language is the track's.
    assert!(!tags.contains_key("encoder"));
    assert!(!tags.contains_key("language"));
}

#[test]
fn files_without_tags_have_none() {
    assert!(report("pieria-mkv", "hevc-hdr10.mkv").tags.is_empty());
    assert!(report("pieria-ts", "hevc-ac3.m2ts").tags.is_empty());
}

#[test]
fn names_matroska_tags_in_languages_as_ffprobe_does() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/tags-languages-ffprobe.txt");
    let want: BTreeMap<String, String> = std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| line.split_once('=').unwrap())
        .map(|(name, value)| (name.to_lowercase(), value.to_owned()))
        .filter(|(name, _)| !NOT_TAGS.contains(&name.as_str()))
        .collect();
    let tags = report("pieria-probe", "tags-languages.mka").tags;
    assert_eq!(tags, want);
    // A tag marked as the default comes without its language too, so a host finds `title`.
    assert_eq!(tags["title"], "Title");
    assert_eq!(tags["title-eng"], "Title");
    // The BCP 47 language isn't in the name: ffprobe doesn't read it.
    assert_eq!(tags["synopsis"], "Synopsis");
    assert!(!tags.contains_key("synopsis-fr"));
}

#[test]
fn gives_an_avi_files_texts_as_ffprobe_names_them() {
    let ffprobe = include_str!("files/tags-avi-ffprobe.txt");
    let expected: BTreeMap<_, _> = ffprobe
        .lines()
        .filter_map(|line| line.split_once('='))
        // The encoder's name.
        .filter(|(name, _)| *name != "software")
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    assert_eq!(expected.len(), 9);
    assert_eq!(report("pieria-probe", "tags.avi").tags, expected);
}
