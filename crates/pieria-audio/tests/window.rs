//! Decoding from near a time (`each_block_from`): where Matroska's cues and MP4's sample tables
//! say to start reading, and where each block sits, checked on a ramp at 4,410 Hz whose every
//! sample is its place in the stream, in FLAC frames of 512 samples (116.1 ms, so Matroska's
//! millisecond times are a sample or two off).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block_from};
use pieria_core::Limits;

fn read(name: &str) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// The ramp's sample at `position`: it rises by one from -15000 and starts again after 30000.
fn ramp(position: i64) -> i32 {
    (position.rem_euclid(30_000) - 15_000) as i32
}

/// Each block's position and first sample, decoding `data` from `from_ns`.
fn blocks(data: &[u8], from_ns: u64) -> Vec<(i64, i32, usize)> {
    let mut out = Vec::new();
    each_block_from(
        data,
        None,
        &Limits::default(),
        from_ns,
        |_| {},
        |audio, _, at| {
            let Audio::Int(b) = audio else {
                panic!("FLAC decodes to integers")
            };
            out.push((at, b.samples[0], b.len));
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    out
}

#[test]
fn every_block_sits_where_its_samples_say() {
    for name in ["pcm-ramp.mka", "pcm-ramp.mp4"] {
        let data = read(name);
        for from_ns in [
            0,
            1_250_000_000,
            2_345_000_000,
            3_500_000_000,
            4_999_000_000,
        ] {
            let blocks = blocks(&data, from_ns);
            assert!(!blocks.is_empty(), "{name} from {from_ns}");
            let settled = blocks[0].0 + 4_410;
            for &(at, first, _) in &blocks {
                // Within Matroska's precision, half a millisecond, from the first; exact once
                // a second of blocks' times has narrowed it down. MP4's times are samples.
                let off = (i64::from(first) - i64::from(ramp(at))).abs();
                let within = if name.ends_with(".mka") && at < settled {
                    2
                } else {
                    0
                };
                assert!(
                    off <= within,
                    "{name} from {from_ns}, block at {at}: {off} off"
                );
            }
            // Blocks follow on from one another, once settled.
            for pair in blocks.windows(2).filter(|p| p[0].0 >= settled) {
                assert_eq!(
                    pair[0].0 + pair[0].2 as i64,
                    pair[1].0,
                    "{name} from {from_ns}"
                );
            }
        }
    }
}

#[test]
fn reading_starts_near_the_time_asked_for() {
    for name in ["pcm-ramp.mka", "pcm-ramp.mp4"] {
        let data = read(name);
        // From the start, the first block is the stream's first.
        assert_eq!(blocks(&data, 0)[0].0, 0, "{name}");
        // From 3.5 s, reading starts a second or so before it, not at the start: at the
        // cluster or sample at or before 2.5 s, Matroska's clusters a second long.
        let first = blocks(&data, 3_500_000_000)[0].0;
        assert!(
            first > 0 && first <= 2_500 * 4_410 / 1_000,
            "{name}: {first}"
        );
        assert!(first >= 1_400 * 4_410 / 1_000, "{name}: {first}");
    }
}
