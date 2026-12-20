//! Chapters through the probe's report, checked against what ffprobe read of the same
//! committed files (`chapters-ffprobe.txt`): ID3v2 chapter frames, Vorbis comment chapters,
//! Nero's MP4 chapter list and Matroska's chapters.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;

#[allow(
    dead_code,
    reason = "chapters need neither common::video nor common::audio"
)]
mod common;

use common::report;

/// A chapter as ffprobe prints it: start and end in microseconds, and the title.
type Printed = (i64, i64, Option<String>);

fn micros(text: &str) -> i64 {
    let (whole, fraction) = text.split_once('.').unwrap();
    whole.parse::<i64>().unwrap() * 1_000_000 + fraction.parse::<i64>().unwrap()
}

/// ffprobe's chapters for each file named in `chapters-ffprobe.txt`.
fn reference() -> BTreeMap<String, Vec<Printed>> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/chapters-ffprobe.txt");
    let mut out: BTreeMap<String, Vec<Printed>> = BTreeMap::new();
    let mut file = String::new();
    for line in std::fs::read_to_string(path).unwrap().lines() {
        let fields: Vec<&str> = line.splitn(3, ',').collect();
        match fields[..] {
            [start, end] => {
                out.entry(file.clone())
                    .or_default()
                    .push((micros(start), micros(end), None))
            }
            [start, end, title] => out.entry(file.clone()).or_default().push((
                micros(start),
                micros(end),
                Some(title.to_owned()),
            )),
            _ => file = line.to_owned(),
        }
    }
    out
}

fn chapters(crate_name: &str, name: &str) -> Vec<Printed> {
    report(crate_name, name)
        .chapters
        .iter()
        .map(|c| {
            let us = |ns: u64| i64::try_from(ns / 1000).unwrap();
            (us(c.start_ns), us(c.end_ns.unwrap()), c.title.clone())
        })
        .collect()
}

#[test]
fn reads_the_chapters_ffprobe_reads() {
    let reference = reference();
    for (crate_name, name) in [
        ("pieria-probe", "chapters.mp3"),
        ("pieria-probe", "chapters.flac"),
        ("pieria-probe", "chapters.ogg"),
        ("pieria-probe", "chapters-nero0.m4a"),
        ("pieria-probe", "chapters-nero1.m4a"),
        ("pieria-mkv", "h264-aac-srt.mkv"),
    ] {
        assert_eq!(chapters(crate_name, name), reference[name], "{name}");
    }
}

#[test]
fn reads_id3v2_3_chapter_frames_in_the_tags_order() {
    let mut want = reference()["chapters-v23.mp3"].clone();
    // ffprobe titles a chapter without a title frame by its element ID; it has no title.
    assert_eq!(want[2].2.as_deref(), Some("c2"));
    want[2].2 = None;
    assert_eq!(chapters("pieria-probe", "chapters-v23.mp3"), want);
}

#[test]
fn takes_a_numbers_later_comments_and_runs_chapters_in_time_order() {
    // Chapter 2 starts before chapter 1, and chapter 1's start and name each come twice: the
    // later ones count, and each chapter ends where the next in time starts.
    let reference = reference();
    assert_eq!(
        chapters("pieria-probe", "chapters-twice.flac"),
        reference["chapters-twice.flac"]
    );
}
