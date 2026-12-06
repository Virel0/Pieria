use super::*;
use crate::hybrid::{Hybrid, alias};
use crate::polyphase::Polyphase;

/// A test signal: two tones and a click.
fn signal(len: usize) -> Vec<f32> {
    (0..len)
        .map(|n| {
            let t = n as f64 / 44100.0;
            let click = if n % 3000 == 1500 { 0.5 } else { 0.0 };
            (0.3 * (2.0 * PI * 440.0 * t).sin() + 0.2 * (2.0 * PI * 5123.0 * t).sin() + click)
                as f32
        })
        .collect()
}

/// Encodes `x` with the block types `types` (one per granule) and decodes it back with the
/// decoder's synthesis.
fn round_trip(x: &[f32], types: &[u8]) -> Vec<f32> {
    let mut padded = vec![0.0f32; HISTORY];
    padded.extend_from_slice(x);
    padded.resize(HISTORY + 576 * types.len(), 0.0);
    let mut before: Slots = [[0.0; 32]; 18];
    let (mut hybrid, mut bank) = (Hybrid::default(), Polyphase::default());
    let mut out = vec![0.0f32; 576 * types.len()];
    for (g, &block_type) in types.iter().enumerate() {
        let mut now: Slots = [[0.0; 32]; 18];
        analyse(&padded[576 * g..576 * g + HISTORY + 576], &mut now);
        let mut lines = [0.0f32; 576];
        mdct(&before, &now, block_type, &mut lines);
        before = now;
        let long = if block_type == 2 { 0 } else { 32 };
        alias(&mut lines, long);
        let mut slots = [[0.0f32; 32]; 18];
        hybrid.granule(&lines, block_type, long, &mut slots);
        bank.granule(&slots, &mut out[576 * g..576 * (g + 1)]);
    }
    out
}

/// The delay and the largest difference from the input delayed by it, over the samples after
/// the first granules.
fn best(x: &[f32], y: &[f32]) -> (usize, f32) {
    (0..1200)
        .map(|d| {
            let worst = (1600..y.len() - 600)
                .map(|n| (y[n] - x.get(n - d).copied().unwrap_or(0.0)).abs())
                .fold(0.0f32, f32::max);
            (d, worst)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
}

#[test]
fn long_blocks_come_back_through_the_decoders_synthesis() {
    let x = signal(576 * 12);
    let y = round_trip(&x, &[0; 14]);
    let (delay, worst) = best(&x, &y);
    assert_eq!(delay, DELAY, "{worst}");
    assert!(worst < 2e-4, "{worst}");
}

#[test]
fn switched_blocks_come_back_through_the_decoders_synthesis() {
    let x = signal(576 * 12);
    let types = [0, 0, 1, 2, 2, 3, 0, 1, 2, 3, 1, 2, 3, 0];
    let y = round_trip(&x, &types);
    let (delay, worst) = best(&x, &y);
    assert_eq!(delay, DELAY, "{worst}");
    assert!(worst < 2e-4, "{worst}");
}
