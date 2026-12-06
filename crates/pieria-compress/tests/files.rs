//! Compresses the source `tests/files/make.sh` makes and checks the result against what
//! ffmpeg's `acompressor` made of it, sample for sample, within two units in the last place of
//! an `f32` (or of 0.001, for samples smaller than that).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::PathBuf;

use pieria_compress::{Compressor, parse};

fn floats(name: &str) -> Vec<f32> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path)
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f32::from_le_bytes(b))
        .collect()
}

/// The gap between `x`, a positive float, and the next float up.
fn ulp(x: f32) -> f32 {
    f32::from_bits(x.to_bits() + 1) - x
}

fn check(options: &str, expected: &str) {
    let source = floats("source.f32");
    let want = floats(expected);
    let mut c = Compressor::new(parse(options).unwrap(), 8000).unwrap();
    // In blocks of 500 samples per channel, planar, as decoders hand them out.
    let mut worst = 0f32;
    for (b, frames) in source.chunks(1000).enumerate() {
        let len = frames.len() / 2;
        let mut planar: Vec<f32> = (0..2)
            .flat_map(|ch| frames.iter().skip(ch).step_by(2).copied())
            .collect();
        c.process(&mut planar, 2, len);
        for i in 0..len {
            for ch in 0..2 {
                let w = want[(b * 500 + i) * 2 + ch];
                let g = planar[ch * len + i];
                worst = worst.max((g - w).abs() / ulp(w.abs().max(1e-3)));
            }
        }
    }
    assert!(worst <= 2.0, "{expected}: {worst} units in the last place");
}

#[test]
fn compresses_as_acompressor_does() {
    check(
        "threshold=0.063:ratio=3:attack=10:release=250:makeup=2",
        "dialogue.f32",
    );
    check("", "default.f32");
}
