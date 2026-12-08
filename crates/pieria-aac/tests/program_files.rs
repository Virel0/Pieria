//! Decodes streams laid out by program configurations, from ffmpeg's encoder and crafted by
//! `src/tables/program_measure.py`, and compares every fourth sample of every channel with
//! ffmpeg's decode in the order the program lists the channels.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_aac::{Decoder, Speaker};
use pieria_headers::aac::parse_adts;

fn read(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Decodes the ADTS stream `name` and compares it with its `-ffmpeg.f32`; returns the decoder
/// and how many frames each channel count came in, in order.
fn against_ffmpeg(name: &str) -> (Decoder, Vec<(u8, usize)>) {
    let data = read(&format!("{name}.aac"));
    let mut decoder = Decoder::from_adts(&parse_adts(&data).unwrap()).unwrap();
    let mut channels: Vec<Vec<f32>> = Vec::new();
    let mut counts: Vec<(u8, usize)> = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (block, used) = decoder.decode_adts(&data[at..]).unwrap();
        match counts.last_mut() {
            Some((n, frames)) if *n == block.channels => *frames += 1,
            _ => counts.push((block.channels, 1)),
        }
        channels.resize(usize::from(block.channels), Vec::new());
        for (c, out) in channels.iter_mut().enumerate() {
            out.extend(block.channel(c).unwrap().iter().step_by(4));
        }
        at += used;
    }
    let bytes = read(&format!("{name}-ffmpeg.f32"));
    let want: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let ours: Vec<f32> = channels.concat();
    assert_eq!(ours.len(), want.len(), "{name}");
    let peak = want.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.01, "{name}: {peak}");
    for (i, (a, b)) in ours.iter().zip(&want).enumerate() {
        assert!((a - b).abs() <= 2e-6, "{name} sample {i}: {a} against {b}");
    }
    (decoder, counts)
}

use Speaker::*;

#[test]
fn ffmpeg_encoders_programs_match_ffmpeg() {
    let (d, counts) = against_ffmpeg("ff-hexagonal-32k-chirp");
    assert_eq!(counts, [(6, 12)]);
    let hexagonal = [
        FrontCentre,
        FrontLeft,
        FrontRight,
        BackLeft,
        BackRight,
        BackCentre,
    ];
    assert_eq!(d.program().unwrap().speakers(), hexagonal);
    let (d, counts) = against_ffmpeg("ff-7.1wide-16k-sine");
    assert_eq!(counts, [(8, 7)]);
    let wide = [
        FrontCentre,
        FrontLeftCentre,
        FrontRightCentre,
        FrontLeft,
        FrontRight,
        BackLeft,
        BackRight,
        LowFrequency,
    ];
    assert_eq!(d.program().unwrap().speakers(), wide);
}

/// Ten channels with two low-frequency ones, the side pair two singles, each frame's elements
/// in a new order, and a second program in the first frame, read past.
#[test]
fn elements_find_their_place_by_tag() {
    let (d, counts) = against_ffmpeg("program-order");
    assert_eq!(counts, [(10, 12)]);
    let speakers = [
        FrontCentre,
        FrontLeft,
        FrontRight,
        SideLeft,
        SideRight,
        BackLeft,
        BackRight,
        BackCentre,
        LowFrequency,
        LowFrequency2,
    ];
    assert_eq!(d.program().unwrap().speakers(), speakers);
}

/// Programs in frames change the elements of a 3.0 stream: the n-th element of each kind takes
/// the overlap the n-th of that kind left, kept while a layout lacks it.
#[test]
fn a_new_program_keeps_each_kinds_overlap_in_turn() {
    assert_eq!(against_ffmpeg("program-change").1, [(3, 16)]);
}

/// ADTS with configuration 2: a program in one frame lays out that frame alone.
#[test]
fn a_channel_configuration_returns_after_a_program() {
    let (d, counts) = against_ffmpeg("program-reset");
    assert_eq!(counts, [(2, 8)]);
    assert!(d.program().is_none());
}
