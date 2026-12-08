//! Decodes HE-AACv2 streams whole through the public path and compares both channels with
//! ffmpeg's decode: crafted streams whose frames cover what ffmpeg carries between frames with
//! and without parametric stereo data (`ps_decode_measure.py`,
//! `docs/observations/aac-ps-decode.md`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_aac::Decoder;
use pieria_headers::aac::parse_adts;

/// Every sample within this share of ffmpeg's peak: the streams measured 9.1e-7 at most.
const BOUND: f32 = 1e-6;

fn read(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Every 16th pair of samples of the stream's decode, as the files keep ffmpeg's.
fn decode(data: &[u8]) -> Vec<f32> {
    let header = parse_adts(data).unwrap();
    let mut decoder = Decoder::from_adts(&header).unwrap();
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (block, used) = decoder.decode_adts(&data[at..]).unwrap();
        assert_eq!(
            (block.sample_rate, block.channels, block.len),
            (32_000, 2, 2048)
        );
        let (left, right) = (block.channel(0).unwrap(), block.channel(1).unwrap());
        for i in (0..block.len).step_by(16) {
            out.extend([left[i], right[i]]);
        }
        at += used;
    }
    out
}

/// The largest difference per frame, as a share of ffmpeg's peak; fails past [`BOUND`].
fn against_ffmpeg(name: &str) {
    let ours = decode(&read(&format!("ps-decode-{name}.aac")));
    let want: Vec<f32> = read(&format!("ps-decode-{name}-ffmpeg.f32"))
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    assert_eq!(ours.len(), want.len());
    let peak = want.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    let per_frame: Vec<f32> = ours
        .chunks(256)
        .zip(want.chunks(256))
        .map(|(a, b)| {
            a.iter()
                .zip(b)
                .fold(0.0f32, |d, (x, y)| d.max((x - y).abs()))
                / peak
        })
        .collect();
    let shown: Vec<String> = per_frame.iter().map(|v| format!("{v:.1e}")).collect();
    assert!(peak > 0.3, "{peak}");
    let largest = per_frame.iter().fold(0.0f32, |d, v| d.max(*v));
    assert!(largest < BOUND, "{name}: per frame {}", shown.join(" "));
}

/// Frames without parametric stereo data after frames of one, two and four envelopes, coded
/// borders, an appended envelope and a frame of none, and at the start; a refused frame, one
/// without data after it, and the header after both.
#[test]
fn frames_without_data_match_ffmpeg() {
    against_ffmpeg("a");
}

/// Refusals of each kind, the headerless frames after them that ffmpeg reads but doesn't mix
/// (IPD and OPD turned on and off by them), and the headers after.
#[test]
fn refusals_match_ffmpeg() {
    against_ffmpeg("b");
}

/// Grid changes followed by frames without data, a first frame on 34 bands, frames without SBR
/// data, SBR data refused for a level, and a header narrowing SBR's range.
#[test]
fn grids_and_sbr_changes_match_ffmpeg() {
    against_ffmpeg("c");
}

/// Parametric stereo starting at the fifth frame of a stream: two channels the same before it,
/// and the mixing fading in from silence at it, as at a stream's start.
#[test]
fn a_late_start_matches_ffmpeg() {
    against_ffmpeg("late");
}

/// A random plan of all of the above.
#[test]
fn a_random_plan_matches_ffmpeg() {
    against_ffmpeg("r0");
}

/// A frame of no envelopes refused for the value it holds after its extension turned IPD and
/// OPD on, which stay on; refused headers moving between the grids, the headerless frames after
/// them read by those headers, and headers keeping the grid those frames moved to: ffmpeg's
/// decorrelator carries on in the other split.
#[test]
fn refused_headers_match_ffmpeg() {
    against_ffmpeg("d");
}

/// A frame refused for reading past its extension, which counts as read; a header with IID and
/// ICC off, which keeps the grid; a headerless frame read past the end of its data.
#[test]
fn frames_read_but_refused_match_ffmpeg() {
    against_ffmpeg("e");
}
