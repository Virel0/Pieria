//! Runs `pieria convert --copy-tags` on `pieria-probe`'s tagged music files to every format, as
//! Melete converts music, and checks the tags it wrote, read back by `pieria_probe::tags`, against
//! what ffprobe read of ffmpeg's conversions (`tags-ffprobe.txt`, `tags-chunks-ffprobe.txt`); and that FLAC keeps every
//! sample.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::Command;

use pieria_audio::Audio;
use pieria_core::Limits;

/// What ffprobe reports that isn't a tag: the encoder that wrote the file, an MP4 file's brands,
/// language and handler; and the gapless comment Pieria's MP3 files carry and ffmpeg's don't.
const NOT_TAGS: [&str; 7] = [
    "encoder",
    "language",
    "handler_name",
    "major_brand",
    "minor_version",
    "compatible_brands",
    "itunsmpb",
];

fn probe_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-probe/tests/files")
        .join(name)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pieria-tags-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn reference(file: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let text = std::fs::read_to_string(probe_file(file)).unwrap();
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut heading = String::new();
    for line in text.lines() {
        match line.split_once('=') {
            Some((name, value)) => {
                if !NOT_TAGS.contains(&name.to_lowercase().as_str()) {
                    let tags = out.entry(heading.clone()).or_default();
                    tags.insert(name.to_lowercase(), value.to_owned());
                }
            }
            None => {
                heading = line.to_owned();
                out.entry(heading.clone()).or_default();
            }
        }
    }
    out
}

fn tags_of(path: &Path) -> BTreeMap<String, String> {
    let file = std::fs::File::open(path).unwrap();
    pieria_probe::tags::read(&file, &Limits::default())
        .unwrap()
        .into_iter()
        .map(|(n, v)| (n.to_lowercase(), v))
        .filter(|(n, _)| !NOT_TAGS.contains(&n.as_str()))
        .collect()
}

fn convert(source: &Path, out: &Path, to: &str, extra: &[&str]) {
    let output = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .arg("convert")
        .arg(source)
        .arg(out)
        .args(["--to", to])
        .args(extra)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{to}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The formats converted to, and their files' endings.
const TARGETS: [(&str, &str); 5] = [
    ("flac", "flac"),
    ("alac", "m4a"),
    ("aac", "m4a"),
    ("mp3", "mp3"),
    ("opus", "opus"),
];

#[test]
fn copies_tags_as_ffmpeg_does() {
    let reference = reference("tags-ffprobe.txt");
    let dir = scratch("copy");
    for source in [
        "tags.flac",
        "tags-taggers.flac",
        "tags.mp3",
        "tags-v23.mp3",
        "tags.m4a",
        "tags.opus",
    ] {
        for (to, ext) in TARGETS {
            let out = dir.join(format!("{source}.{ext}"));
            convert(&probe_file(source), &out, to, &["--copy-tags"]);
            // ffmpeg reads an Ogg file's tags as its stream's, which `-map_metadata 0` doesn't
            // copy; Pieria copies them, as it does FLAC's.
            let like = if source == "tags.opus" {
                "tags.flac"
            } else {
                source
            };
            let want = &reference[&format!("{like} -> {to}")];
            assert_eq!(&tags_of(&out), want, "{source} to {to}");
        }
    }
}

#[test]
fn copies_wav_aiff_and_wavpack_tags_as_ffmpeg_does() {
    let reference = reference("tags-chunks-ffprobe.txt");
    let dir = scratch("copy-chunks");
    for source in [
        "tags.wav",
        "tags-rf64.wav",
        "tags-id3.wav",
        "tags.aiff",
        "tags-id3.aiff",
        "tags.wv",
        "tags-id3v1.wv",
    ] {
        for (to, ext) in TARGETS {
            let out = dir.join(format!("{source}.{ext}"));
            convert(&probe_file(source), &out, to, &["--copy-tags"]);
            let want = &reference[&format!("{source} -> {to}")];
            assert!(want.len() >= 3, "{source} to {to}");
            assert_eq!(&tags_of(&out), want, "{source} to {to}");
        }
    }
}

#[test]
fn tags_given_win_and_none_are_copied_unasked() {
    let dir = scratch("given");
    let out = dir.join("given.flac");
    convert(
        &probe_file("tags.flac"),
        &out,
        "flac",
        &[
            "--copy-tags",
            "--tag",
            "title=Another",
            "--tag",
            "track=4/9",
        ],
    );
    let tags = tags_of(&out);
    assert_eq!(
        (tags["title"].as_str(), tags["track"].as_str()),
        ("Another", "4/9")
    );
    assert_eq!(tags["artist"], "Some Artist");
    let out = dir.join("plain.flac");
    convert(&probe_file("tags.flac"), &out, "flac", &[]);
    assert!(tags_of(&out).is_empty());
}

/// Every sample of a file's first audio stream, interleaved, with its bit depth.
fn samples(path: &Path) -> (Vec<i32>, u8) {
    let file = std::fs::File::open(path).unwrap();
    let (mut all, mut depth) = (Vec::new(), 0);
    pieria_audio::each_block(&file, None, &Limits::default(), |audio, _| {
        let Audio::Int(b) = audio else {
            panic!("integer audio")
        };
        depth = b.bits_per_sample;
        b.interleave(&mut all);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (all, depth)
}

#[test]
fn flac_keeps_every_sample() {
    let dir = scratch("samples");
    let audio = |name: &str| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../pieria-audio/tests/files")
            .join(name)
    };
    // 16-bit 5.1 WAV, 24-bit stereo RF64, a FLAC file.
    for name in ["pcm.wav", "pcm-rf64.wav", "flac.flac"] {
        let out = dir.join(format!("{name}.flac"));
        convert(&audio(name), &out, "flac", &[]);
        assert_eq!(samples(&out), samples(&audio(name)), "{name}");
    }
}

#[test]
fn tags_given_win_in_opus_too() {
    let dir = scratch("given-opus");
    let out = dir.join("given.opus");
    convert(
        &probe_file("tags.flac"),
        &out,
        "opus",
        &["--copy-tags", "--tag", "title=Another"],
    );
    let tags = tags_of(&out);
    assert_eq!(tags["title"], "Another");
    assert_eq!(tags["artist"], "Some Artist");
}
