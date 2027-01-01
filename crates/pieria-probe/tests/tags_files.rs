//! Reads the tags of the music files `tests/files/make.sh` made, and checks them against what
//! ffprobe read of the same files (`tags-ffprobe.txt`, `tags-chunks-ffprobe.txt`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use pieria_core::Limits;

/// What ffprobe reports that isn't a tag of the file: the encoder that wrote it, and an MP4
/// file's brands, language and handler.
const NOT_TAGS: [&str; 6] = [
    "encoder",
    "language",
    "handler_name",
    "major_brand",
    "minor_version",
    "compatible_brands",
];

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// ffprobe's tags for each heading of `file`, names in lower case.
fn reference(file: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let text = std::fs::read_to_string(path(file)).unwrap();
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut heading = String::new();
    for line in text.lines() {
        match line.split_once('=') {
            Some((name, value)) if !NOT_TAGS.contains(&name.to_lowercase().as_str()) => {
                let tags = out.entry(heading.clone()).or_default();
                tags.insert(name.to_lowercase(), value.to_owned());
            }
            Some(_) => {}
            None => {
                heading = line.to_owned();
                out.entry(heading.clone()).or_default();
            }
        }
    }
    out
}

fn read(name: &str) -> BTreeMap<String, String> {
    let file = std::fs::File::open(path(name)).unwrap();
    pieria_probe::tags::read(&file, &Limits::default())
        .unwrap()
        .into_iter()
        .map(|(n, v)| (n.to_lowercase(), v))
        .collect()
}

#[test]
fn reads_what_ffprobe_reads() {
    let reference = reference("tags-ffprobe.txt");
    for name in [
        "tags.flac",
        "tags-taggers.flac",
        "tags.mp3",
        "tags-v23.mp3",
        "tags.m4a",
        "tags.opus",
    ] {
        assert_eq!(read(name), reference[name], "{name}");
    }
}

#[test]
fn reads_what_ffprobe_reads_of_wav_aiff_and_wavpack_files() {
    let reference = reference("tags-chunks-ffprobe.txt");
    for name in [
        "tags.wav",
        "tags-rf64.wav",
        "tags-id3.wav",
        "tags.aiff",
        "tags-id3.aiff",
        "tags.wv",
        "tags-id3v1.wv",
    ] {
        assert!(reference[name].len() >= 3, "{name}");
        assert_eq!(read(name), reference[name], "{name}");
        // The probe's report gives the same.
        let file = std::fs::File::open(path(name)).unwrap();
        let report = pieria_probe::probe(&file, &Limits::default()).unwrap();
        assert_eq!(report.tags, reference[name], "{name}");
    }
}

#[test]
fn reads_taggers_names_as_ffmpeg_does() {
    let tags = read("tags-taggers.flac");
    // A name given twice, its values joined; TRACKNUMBER and DESCRIPTION renamed; the encoder
    // and the channel mask left out.
    assert_eq!(tags["artist"], "Some Artist;Second Artist");
    assert_eq!(tags["track"], "3");
    assert_eq!(tags["tracktotal"], "12");
    assert_eq!(tags["comment"], "A comment");
    assert!(!tags.contains_key("encoder"));
    assert!(!tags.contains_key("waveformatextensible_channel_mask"));
    let tags = read("tags-v23.mp3");
    // ID3v2.3's year and day as one date, a genre by its number, UTF-16 text.
    assert_eq!(tags["date"], "2024-05-03");
    assert_eq!(tags["genre"], "Ambient");
    assert_eq!(tags["title"], "Tone Title");
}

#[test]
fn files_without_tags_have_none() {
    let none: &[u8] = b"RIFF\0\0\0\0WAVEfmt ";
    assert!(
        pieria_probe::tags::read(none, &Limits::default())
            .unwrap()
            .is_empty()
    );
    let empty: &[u8] = b"";
    assert!(
        pieria_probe::tags::read(empty, &Limits::default())
            .unwrap()
            .is_empty()
    );
}
