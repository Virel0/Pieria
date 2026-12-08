//! AAC laid out by a program configuration, against ffmpeg: ffmpeg's encoder's quad, whose
//! program sits in the config in MP4 and Matroska and in the first frame in ADTS
//! (`tests/files/make.sh` made the files and `aac-program.txt`, ffmpeg's decode of each in the
//! order the program lists the channels); and the streams `pieria-aac` crafted, whose frames
//! change the program.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block};
use pieria_core::Limits;
use pieria_probe::speakers::{C, CS, L, LFE1, LFE2, LS, LSR, LSS, R, RS, RSR, RSS};

fn here(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// Each block's speakers, and each channel's samples.
fn decode(path: PathBuf) -> (Vec<Vec<u32>>, Vec<Vec<f32>>) {
    let data = std::fs::read(path).unwrap();
    let mut speakers: Vec<Vec<u32>> = Vec::new();
    let mut channels: Vec<Vec<f32>> = Vec::new();
    each_block(data.as_slice(), None, &Limits::default(), |audio, order| {
        let Audio::Float(b) = audio else {
            panic!("AAC decodes to floats")
        };
        if speakers.last().is_none_or(|s| s != order) {
            speakers.push(order.to_vec());
        }
        channels.resize(usize::from(b.channels), Vec::new());
        for (c, out) in channels.iter_mut().enumerate() {
            out.extend_from_slice(b.channel(c).unwrap());
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (speakers, channels)
}

#[test]
fn quad_matches_ffmpeg_in_every_container() {
    let text = std::fs::read_to_string(here("aac-program.txt")).unwrap();
    let mut checked = 0;
    for line in text.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let (name, c): (&str, usize) = (f[0], f[1].parse().unwrap());
        let length: usize = f[3].parse().unwrap();
        let (speakers, channels) = decode(here(name));
        // ffmpeg's back pair, alone, is the surrounds.
        assert_eq!(speakers, [vec![L, R, LS, RS]], "{name}");
        let ours = &channels[c];
        assert_eq!(ours.len(), length, "{name}");
        for (i, want) in f[5..].iter().enumerate() {
            let want: f32 = want.parse().unwrap();
            let got = ours[i * (length - 1) / 47];
            assert!(
                (got - want).abs() <= 1e-5,
                "{name} {c} point {i}: {got} against {want}"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, 12);
}

#[test]
fn speakers_follow_the_program() {
    let aac = |name: &str| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../pieria-aac/tests/files")
            .join(name)
    };
    // Side and back pairs together are the side and rear surrounds; the back single the
    // centre surround; two low-frequency channels.
    let (speakers, _) = decode(aac("program-order.aac"));
    assert_eq!(
        speakers,
        [vec![C, L, R, LSS, RSS, LSR, RSR, CS, LFE1, LFE2]]
    );
    // A program in a frame of a stream with channel configuration 2 lays out that frame alone,
    // with the same speakers.
    let (speakers, _) = decode(aac("program-reset.aac"));
    assert_eq!(speakers, [vec![L, R]]);
}
