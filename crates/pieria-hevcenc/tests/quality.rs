//! Streams coded to a constant quality: they decode to the encoder's reconstruction on any
//! number of threads, fades and all; a finer quality is more bits and less error, and takes
//! fewer than a constant quantiser with as much; and with a cap a decoder's buffer doesn't run
//! empty.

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
use pieria_hevcenc::{Cap, Coded, Rate, Settings, encode};

fn settings(size: [u32; 2], depth: u8, quality: u8, cap: Option<[u64; 2]>) -> Settings {
    let cap = cap.map(|[most, buffer]| Cap { most, buffer });
    Settings {
        width: size[0],
        height: size[1],
        bit_depth: depth,
        frame_rate: (25, 1),
        rate: Rate::Quality { quality, cap },
        between: 3,
        reconstruction: true,
        sample_aspect_ratio: None,
    }
}

/// `raw`, frames of `each` bytes, from black to as it is over all of them.
fn faded(mut raw: Vec<u8>, each: usize, depth: u8) -> Vec<u8> {
    let count = (raw.len() / each) as u32;
    for (n, frame) in raw.chunks_mut(each).enumerate() {
        let keep = |v: u32| v * (n as u32 + 1) / count;
        if depth == 8 {
            frame.iter_mut().for_each(|v| *v = keep((*v).into()) as u8);
            continue;
        }
        for sample in frame.as_chunks_mut::<2>().0 {
            let v = keep(u16::from_le_bytes(*sample).into()) as u16;
            *sample = (v & 0xFFC0).to_le_bytes();
        }
    }
    raw
}

fn squares(a: &[u8], b: &[u8]) -> u64 {
    let pairs = a.iter().zip(b);
    pairs.map(|(&a, &b)| u64::from(a.abs_diff(b)).pow(2)).sum()
}

#[test]
fn streams_decode_as_reconstructed_on_any_number_of_threads() {
    let cases = [
        ("pan", [96, 64], 8, 20, None),
        ("cuts", [96, 64], 8, 28, Some([80_000, 160_000])),
        ("noise", [64, 48], 8, 12, Some([60_000, 60_000])),
        ("parts", [72, 136], 10, 23, None),
        ("fade", [136, 72], 8, 18, None),
        ("fade", [96, 80], 10, 26, Some([90_000, 90_000])),
        ("still", [16, 18], 8, 0, None),
        ("fast", [200, 152], 8, 51, None),
    ];
    for (kind, size, depth, quality, cap) in cases {
        let s = settings(size, depth, quality, cap);
        let raw = if kind == "fade" {
            let raw = moving("parts", size, depth, 22);
            let each = raw.len() / 22;
            faded(raw, each, depth)
        } else {
            moving(kind, size, depth, 22)
        };
        let coded = encoded(s, 9, 1, &raw).unwrap();
        assert_eq!(coded.len(), 22);
        let (stream, frames) = joined(&coded);
        assert!(
            decoded(&stream) == frames,
            "{kind}: Pieria's decoder differs"
        );
        for threads in [2, 7] {
            assert!(
                encoded(s, 9, threads, &raw).unwrap() == coded,
                "{kind} on {threads}"
            );
        }
    }
}

#[test]
fn a_finer_quality_is_more_bits_and_less_error() {
    let raw = moving("parts", [176, 144], 8, 24);
    let mut last = (0, u64::MAX);
    for quality in [36, 28, 20, 12] {
        let coded = encoded(settings([176, 144], 8, quality, None), 0, 3, &raw).unwrap();
        let (stream, frames) = joined(&coded);
        let error = squares(&raw, &frames.concat());
        assert!(stream.len() > last.0 && error < last.1, "{quality}");
        last = (stream.len(), error);
    }
}

#[test]
fn a_quality_takes_fewer_bits_than_a_quantiser_that_loses_as_much() {
    for kind in ["pan", "parts", "fade"] {
        let raw = moving(if kind == "fade" { "pan" } else { kind }, [176, 144], 8, 32);
        let each = raw.len() / 32;
        let raw = if kind == "fade" {
            faded(raw, each, 8)
        } else {
            raw
        };
        let of = |rate: Rate| {
            let s = Settings {
                rate,
                ..settings([176, 144], 8, 0, None)
            };
            let (stream, frames) = joined(&encoded(s, 0, 3, &raw).unwrap());
            (stream.len(), squares(&raw, &frames.concat()))
        };
        let (bytes, error) = of(Rate::Quality {
            quality: 24,
            cap: None,
        });
        // The coarsest quantiser that loses no more, between one that does and one that doesn't.
        let (mut finer, mut coarser, mut others) = (10, 40, 0);
        while coarser - finer > 1 {
            let qp = (finer + coarser) / 2;
            let (size, lost) = of(Rate::Quantiser(qp));
            if lost <= error {
                (finer, others) = (qp, size);
            } else {
                coarser = qp;
            }
        }
        assert!(10 * bytes < 9 * others, "{kind}: {bytes} against {others}");
    }
}

/// The least a decoder's buffer holds over `coded`, as in `rate.rs`.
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
fn a_capped_streams_buffer_never_runs_empty() {
    // A fine quality of what takes far more, with buffers of two seconds and of half of one.
    for (kind, depth) in [("cuts", 8), ("noise", 8), ("parts", 10), ("fast", 8)] {
        let raw = moving(kind, [176, 144], depth, 30);
        for cap in [[200_000, 400_000], [300_000, 150_000]] {
            let s = settings([176, 144], depth, 10, Some(cap));
            let coded = encoded(s, 0, 4, &raw).unwrap();
            let least = least_held(&coded, cap, 25.0);
            assert!(least >= 0.0, "{kind} within {cap:?}: {least} bits short");
            let (stream, frames) = joined(&coded);
            assert!(decoded(&stream) == frames, "{kind} within {cap:?}");
        }
    }
}

#[test]
fn a_cap_far_off_changes_little() {
    let raw = moving("parts", [176, 144], 8, 40);
    let bytes = |cap| {
        let s = settings([176, 144], 8, 26, cap);
        joined(&encoded(s, 0, 3, &raw).unwrap()).0.len()
    };
    let (free, held) = (bytes(None), bytes(Some([20_000_000, 40_000_000])));
    assert!(free.abs_diff(held) * 50 < free, "{free} and {held}");
}

#[test]
fn qualities_and_caps_that_make_no_sense_are_refused() {
    let limits = Limits::default();
    let run = |quality, cap| {
        let s = settings([64, 48], 8, quality, cap);
        encode(s, Threads::new(1), &limits, |_| Ok(()))
    };
    let wrong = [
        (52, None),
        (20, Some([0, 1])),
        (20, Some([1, 0])),
        (20, Some([1 << 41, 1])),
        (20, Some([1, 1 << 41])),
    ];
    for (quality, cap) in wrong {
        let refused = run(quality, cap);
        assert!(matches!(refused, Err(Error::Invalid { .. })), "{cap:?}");
    }
    run(51, Some([1, 1])).unwrap();
}
