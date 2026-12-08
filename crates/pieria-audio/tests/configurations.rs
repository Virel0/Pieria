//! AAC in channel configurations 11 (6.1, from Apple's encoder) and 12 (7.1, from ffmpeg's),
//! which only an AudioSpecificConfig carries, against ffmpeg's decode in coded order
//! (`tests/files/make.sh` made the files and `aac-configurations.txt`).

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
use pieria_probe::speakers::{C, CS, L, LFE1, LS, LSR, LSS, R, RS, RSR, RSS};

fn here(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// Each block's speakers, and each channel's samples.
fn decode(name: &str) -> (Vec<Vec<u32>>, Vec<Vec<f32>>) {
    let data = std::fs::read(here(name)).unwrap();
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
fn six_one_and_seven_one_match_ffmpeg() {
    // ffmpeg's 6.1 (back) and 7.1, in coded order: 11's back pair, alone, is the surrounds,
    // and its last single the back centre; 12 is laid out as 7.
    let six_one = [C, L, R, LS, RS, CS, LFE1];
    let seven_one = [C, L, R, LSS, RSS, LSR, RSR, LFE1];
    let text = std::fs::read_to_string(here("aac-configurations.txt")).unwrap();
    let mut checked = 0;
    for line in text.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let (name, c): (&str, usize) = (f[0], f[1].parse().unwrap());
        let length: usize = f[3].parse().unwrap();
        let (speakers, channels) = decode(name);
        let want = if name.contains("6.1") {
            &six_one[..]
        } else {
            &seven_one[..]
        };
        assert_eq!(speakers, [want.to_vec()], "{name}");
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
    assert_eq!(checked, 30);
}
