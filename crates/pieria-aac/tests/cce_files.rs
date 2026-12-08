//! Decodes streams with coupling channel elements crafted by `src/tables/cce_measure.py`, and
//! compares every fourth sample of every channel with ffmpeg's decode, in the order the
//! program lists the channels.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_aac::Decoder;
use pieria_headers::aac::parse_adts;

fn read(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Decodes the ADTS stream `name` and compares it with its `-ffmpeg.f32`; returns how many
/// frames decoded.
fn against_ffmpeg(name: &str, channels: usize) -> usize {
    let data = read(&format!("{name}.aac"));
    let mut decoder = Decoder::from_adts(&parse_adts(&data).unwrap()).unwrap();
    let mut out: Vec<Vec<f32>> = vec![Vec::new(); channels];
    let (mut at, mut frames) = (0, 0);
    while at < data.len() {
        let (block, used) = decoder.decode_adts(&data[at..]).unwrap();
        assert_eq!(usize::from(block.channels), channels, "{name}");
        for (c, o) in out.iter_mut().enumerate() {
            o.extend(block.channel(c).unwrap().iter().step_by(4));
        }
        at += used;
        frames += 1;
    }
    let bytes = read(&format!("{name}-ffmpeg.f32"));
    let want: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let ours: Vec<f32> = out.concat();
    assert_eq!(ours.len(), want.len(), "{name}");
    let peak = want.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.01, "{name}: {peak}");
    for (i, (a, b)) in ours.iter().zip(&want).enumerate() {
        assert!((a - b).abs() <= 2e-6, "{name} sample {i}: {a} against {b}");
    }
    frames
}

/// Two dependent coupling channels on a single and a pair, one added before the targets' TNS
/// and one after, with per-band gains and signs, common gains, a target the program lacks,
/// windows of their own, and places before their targets in the frame.
#[test]
fn dependent_coupling_matches_ffmpeg() {
    assert_eq!(against_ffmpeg("cce-dependent", 3), 16);
}

/// Two independently switched coupling channels on a pair, through long, start, short and
/// stop windows of their own, one at a common gain with sign and scale set.
#[test]
fn independent_coupling_matches_ffmpeg() {
    assert_eq!(against_ffmpeg("cce-independent", 2), 16);
}

/// Configuration 2 with a program in every frame, two pairs and an independently switched
/// element: the configuration's layout comes back between frames, and from frame 8 the
/// program names the second pair a back pair. The element goes on through both, as ffmpeg's
/// output does.
#[test]
fn coupling_goes_on_through_changes_that_keep_the_elements() {
    assert_eq!(against_ffmpeg("cce-changes", 4), 16);
}
