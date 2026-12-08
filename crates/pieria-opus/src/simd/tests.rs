//! The fused code against its twin where this processor runs it, within the tolerances
//! `crate::fuzzing` states and justifies; elsewhere only the twin runs and these check nothing
//! more.

use crate::fuzzing::{SPREAD_TOLERANCE, SYNTHESIS_TOLERANCE, celt_twins, spread};

/// A sequence of numbers that looks random enough, from `seed`.
fn numbers(seed: u32) -> impl Iterator<Item = u32> {
    let mut x = seed;
    std::iter::repeat_with(move || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        x
    })
}

/// The largest difference between two runs of samples of the same length.
fn largest_difference(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(&x, &y)| (f64::from(x) - f64::from(y)).abs())
        .fold(0.0, f64::max)
}

#[test]
fn decoding_matches_its_twin() {
    for seed in 0..256 {
        let mut n = numbers(seed);
        // Frames of random bytes, at every frame size and layout and with every last band.
        let frames: Vec<Vec<u8>> = (0..12)
            .map(|_| {
                let len = 2 + n.next().unwrap_or(0) as usize % 200;
                n.by_ref().take(len).map(|v| (v >> 24) as u8).collect()
            })
            .collect();
        let frames: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
        let size = 120 << (seed % 4);
        let (stream, channels) = (1 + (seed / 4 % 2) as usize, 1 + (seed / 8 % 2) as usize);
        let end = [13, 17, 19, 21][(seed / 16 % 4) as usize];
        let (fused, twin) = celt_twins(&frames, size, channels, stream, end);
        if let Some(fused) = fused {
            let peak = twin.iter().map(|v| f64::from(v.abs())).fold(0.0, f64::max);
            let d = largest_difference(&fused, &twin);
            assert!(
                d <= SYNTHESIS_TOLERANCE * peak,
                "{seed}: {d} for a peak of {peak}"
            );
        }
    }
}

#[test]
fn spreading_matches_its_twin() {
    for seed in 0..4096 {
        let mut n = numbers(seed);
        let mut next = || n.next().unwrap_or(0) as usize;
        let len = 2 + next() % 175;
        let (blocks, k, setting) = (1 << (next() % 4), next() % (len / 2 + 1), 1 + next() % 3);
        let x: Vec<f32> = (0..len)
            .map(|_| (next() as i32 >> 8) as f32 / 8_388_608.0)
            .collect();
        let (fused, twin) = spread(&x, seed % 2 == 0, blocks, k, setting as u32);
        if let Some(fused) = fused {
            let norm = x
                .iter()
                .map(|&v| f64::from(v) * f64::from(v))
                .sum::<f64>()
                .sqrt();
            let d = largest_difference(&fused, &twin);
            assert!(
                d <= SPREAD_TOLERANCE * norm,
                "{seed}: {d} for a norm of {norm}"
            );
        }
    }
}
