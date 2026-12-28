//! Encodes moving pictures and decodes the streams with Pieria's decoder: every picture must
//! come out as the encoder reconstructed it, and the streams must not depend on the threads.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{decoded, encoded, joined, moving};
use pieria_hevcenc::{Rate, Settings};

fn settings(size: [u32; 2], depth: u8, qp: u8, between: u8) -> Settings {
    Settings {
        width: size[0],
        height: size[1],
        bit_depth: depth,
        frame_rate: (25, 1),
        rate: Rate::Quantiser(qp),
        between,
        reconstruction: true,
        sample_aspect_ratio: None,
    }
}

/// Encodes `frames` of `kind` and checks the decoder's frames against the reconstructions.
/// Gives the stream.
fn check(kind: &str, s: Settings, interval: usize, threads: usize, frames: i64) -> Vec<u8> {
    let raw = moving(kind, [s.width, s.height], s.bit_depth, frames);
    let coded = encoded(s, interval, threads, &raw).unwrap();
    assert_eq!(coded.len(), frames as usize);
    let (stream, recon) = joined(&coded);
    let out = decoded(&stream);
    assert_eq!(out.len(), recon.len(), "{kind} {s:?}: frames");
    for (n, (a, b)) in out.iter().zip(&recon).enumerate() {
        let first = a.iter().zip(b).position(|(a, b)| a != b);
        assert!(
            a.len() == b.len() && first.is_none(),
            "{kind} {s:?} every {interval} on {threads}: frame {n} differs at byte {first:?}"
        );
    }
    stream
}

#[test]
fn key_pictures_decode_as_reconstructed() {
    for qp in [10, 22, 30, 40, 51] {
        check("pan", settings([64, 64], 8, qp, 0), 1, 1, 2);
    }
    check("noise", settings([64, 48], 8, 24, 0), 1, 1, 1);
    check("pan", settings([144, 80], 8, 26, 0), 1, 1, 2);
}

#[test]
fn predicted_pictures_decode_as_reconstructed() {
    let kinds = ["pan", "parts", "fast", "cuts", "noise", "still"];
    for (i, kind) in kinds.into_iter().enumerate() {
        for between in 0..4u8 {
            let qp = [20, 27, 34, 41][(i + usize::from(between)) % 4];
            let interval = if (i + usize::from(between)) % 3 == 0 {
                4
            } else {
                0
            };
            check(kind, settings([96, 64], 8, qp, between), interval, 1, 9);
        }
    }
}

#[test]
fn ten_bits_decode_as_reconstructed() {
    for (kind, between, qp) in [
        ("pan", 0, 24),
        ("parts", 3, 30),
        ("noise", 2, 36),
        ("cuts", 1, 18),
    ] {
        check(kind, settings([96, 64], 10, qp, between), 0, 1, 7);
    }
    check("pan", settings([70, 38], 10, 0, 3), 3, 2, 6);
    check("parts", settings([70, 38], 10, 51, 3), 0, 2, 6);
}

#[test]
fn sizes_that_need_a_window_decode_as_reconstructed() {
    for size in [
        [16, 16],
        [18, 16],
        [34, 50],
        [66, 38],
        [130, 70],
        [258, 34],
        [30, 130],
    ] {
        check("parts", settings(size, 8, 28, 3), 5, 1, 7);
    }
}

#[test]
fn the_finest_and_the_coarsest_quantisers_decode_as_reconstructed() {
    for qp in [0, 1, 50, 51] {
        check("parts", settings([64, 48], 8, qp, 3), 0, 1, 6);
        check("noise", settings([64, 48], 8, qp, 1), 0, 1, 3);
    }
}

#[test]
fn the_stream_does_not_depend_on_the_threads() {
    for (kind, depth, counts) in [
        ("parts", 8, &[2, 5][..]),
        ("pan", 10, &[3]),
        ("cuts", 8, &[12]),
    ] {
        let s = settings([144, 112], depth, 30, 3);
        let one = check(kind, s, 6, 1, 8);
        for &threads in counts {
            assert!(one == check(kind, s, 6, threads, 8), "{kind} on {threads}");
        }
    }
}
