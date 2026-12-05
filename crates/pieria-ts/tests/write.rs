//! Writes the frames of the MP4 files `tests/files/make.sh` made, as Melete's copy job has
//! ffmpeg write them, and checks the chunks against ffmpeg's own for the same files.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

mod common;

use std::path::Path;

use pieria_core::Limits;
use pieria_ts::{first_payloads, read};

fn file(name: &str) -> Option<Vec<u8>> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .ok()
}

#[test]
fn chunks_match_ffmpegs_byte_for_byte() {
    // AAC in French; AC-3 with an open-GOP keyframe starting the second chunk; E-AC-3; MP3.
    for name in ["copy-aac", "copy-ac3", "copy-eac3", "copy-mp3"] {
        let (setups, frames) = common::read_mp4(&file(&format!("{name}.mp4")).unwrap());
        let ours = common::write_chunks(&setups, &frames);
        let theirs: Vec<Vec<u8>> = (0..)
            .map_while(|i| file(&format!("{name}.{i}.ts")))
            .collect();
        assert_eq!(ours.len(), 2, "{name}: a chunk per keyframe");
        assert_eq!(ours.len(), theirs.len(), "{name}");
        for (i, (ours, theirs)) in ours.iter().zip(&theirs).enumerate() {
            // ffmpeg also writes a service description table, DVB's, holding only names.
            assert!(
                *ours == common::without_service_table(theirs),
                "{name}, chunk {i}"
            );
        }
    }
}

#[test]
fn joined_chunks_give_every_frame_back() {
    let (setups, frames) = common::read_mp4(&file("copy-aac.mp4").unwrap());
    let joined = common::write_chunks(&setups, &frames).concat();
    let ts = read(&joined[..], &Limits::default()).unwrap();
    let payloads = first_payloads(&joined[..], &ts, 1_000, &Limits::default()).unwrap();
    // Video: one PES packet per frame, at the frame's times plus 1.4 s, with the frame's units
    // after start codes, among the delimiter and parameter sets added. The last packet has no
    // length, so the reader leaves it open.
    let video: Vec<_> = payloads.iter().filter(|p| p.pid == 0x100).collect();
    let source: Vec<_> = frames.iter().filter(|f| f.stream == 0).collect();
    assert_eq!(video.len(), source.len() - 1);
    for (p, f) in video.iter().zip(&source) {
        assert_eq!(p.pts, Some(u64::try_from(f.pts + 126_000).unwrap()));
        let added = |u: &&[u8]| matches!(u[0] & 0x1F, 7..=9);
        let mut units = pieria_headers::nal::annex_b(&p.data);
        let mut theirs = pieria_headers::nal::length_prefixed(&f.data, 4).unwrap();
        units.retain(|u| !added(u));
        theirs.retain(|u| !added(u));
        assert_eq!(units, theirs);
    }
    // Audio: the frames, each after an ADTS header, grouped in PES packets.
    let audio: Vec<u8> = payloads
        .iter()
        .filter(|p| p.pid == 0x101)
        .flat_map(|p| p.data.clone())
        .collect();
    let mut at = 0;
    for f in frames.iter().filter(|f| f.stream == 1) {
        let header = pieria_headers::aac::parse_adts(&audio[at..]).unwrap();
        assert_eq!(&audio[at + 7..at + header.frame_length], &f.data[..]);
        at += header.frame_length;
    }
    assert_eq!(at, audio.len());
}
