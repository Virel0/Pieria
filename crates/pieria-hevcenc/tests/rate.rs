//! Streams held to a bit rate: they decode to the encoder's reconstruction on any number of
//! threads, new scenes start with key pictures, more bits asked for are more bits and less
//! error, and a decoder's buffer, modelled from the pictures' sizes, doesn't run empty on
//! pictures the look ahead can tell the cost of.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{decoded, encoded, joined, moving};
use pieria_core::{Error, Limits, Threads};
use pieria_hevcenc::{Coded, Rate, Settings, encode};

fn settings(size: [u32; 2], depth: u8, [target, most, buffer]: [u64; 3]) -> Settings {
    Settings {
        width: size[0],
        height: size[1],
        bit_depth: depth,
        frame_rate: (25, 1),
        rate: Rate::Bits {
            target,
            most,
            buffer,
        },
        between: 3,
        reconstruction: true,
        sample_aspect_ratio: None,
    }
}

/// The least a decoder's buffer holds over `coded`, in bits: it takes in `most` bits a second
/// up to `buffer`, starts nine tenths full, and gives up each picture's bits as it is decoded,
/// in the order coded (ITU-T H.265, annex C, for a stream of a constant frame rate).
fn least_held(coded: &[Coded], [most, buffer]: [u64; 2], fps: f64) -> f64 {
    let (mut held, mut least) = (0.9 * buffer as f64, f64::MAX);
    for c in coded {
        held -= 8.0 * c.data.len() as f64;
        least = least.min(held);
        held = (held.max(0.0) + most as f64 / fps).min(buffer as f64);
    }
    least
}

#[test]
fn streams_held_to_a_rate_decode_as_reconstructed_on_any_number_of_threads() {
    let cases = [
        ("pan", [96, 64], 8, 40_000),
        ("cuts", [96, 64], 8, 120_000),
        ("noise", [64, 48], 8, 30_000),
        ("parts", [72, 136], 10, 80_000),
    ];
    for (kind, size, depth, target) in cases {
        let s = settings(size, depth, [target, 2 * target, 2 * target]);
        let raw = moving(kind, size, depth, 14);
        let coded = encoded(s, 6, 1, &raw).unwrap();
        assert_eq!(coded.len(), 14);
        let (stream, frames) = joined(&coded);
        assert!(
            decoded(&stream) == frames,
            "{kind}: Pieria's decoder differs"
        );
        for threads in [2, 7] {
            assert!(
                encoded(s, 6, threads, &raw).unwrap() == coded,
                "{kind} on {threads}"
            );
        }
    }
}

#[test]
fn a_new_scene_starts_with_a_key_picture() {
    // `cuts` shows another scene every five pictures.
    let s = settings([96, 64], 8, [100_000, 100_000, 200_000]);
    let raw = moving("cuts", [96, 64], 8, 16);
    let coded = encoded(s, 0, 2, &raw).unwrap();
    for c in &coded {
        assert_eq!(c.key, c.number % 5 == 0, "picture {}", c.number);
    }
    // A scene that moves on has the one it starts with.
    let coded = encoded(s, 0, 2, &moving("pan", [96, 64], 8, 12)).unwrap();
    assert_eq!(coded.iter().filter(|c| c.key).count(), 1);
}

#[test]
fn more_bits_asked_for_are_more_bits_and_less_error() {
    let raw = moving("parts", [176, 144], 8, 24);
    let mut last = (0, u64::MAX);
    for target in [60_000, 150_000, 400_000] {
        let s = settings([176, 144], 8, [target, target, 2 * target]);
        let coded = encoded(s, 0, 3, &raw).unwrap();
        let (stream, frames) = joined(&coded);
        let squares = |(&a, &b): (&u8, &u8)| u64::from(a.abs_diff(b)).pow(2);
        let error: u64 = raw.iter().zip(&frames.concat()).map(squares).sum();
        assert!(
            stream.len() > last.0 && error < last.1,
            "{target} bits a second"
        );
        last = (stream.len(), error);
        // The buffer of two seconds doesn't run empty.
        let least = least_held(&coded, [target, 2 * target], 25.0);
        assert!(least >= 0.0, "{target} bits a second: {least} bits short");
    }
}

#[test]
fn rates_that_make_no_sense_are_refused() {
    let limits = Limits::default();
    for rate in [
        [0, 1, 1],
        [2, 1, 1],
        [1, 1, 0],
        [1, 1 << 41, 1],
        [1, 1, 1 << 41],
    ] {
        let wrong = encode(
            settings([64, 48], 8, rate),
            Threads::new(1),
            &limits,
            |_| Ok(()),
        );
        assert!(matches!(wrong, Err(Error::Invalid { .. })), "{rate:?}");
    }
    encode(
        settings([64, 48], 8, [1, 1, 1]),
        Threads::new(1),
        &limits,
        |_| Ok(()),
    )
    .unwrap();
}
