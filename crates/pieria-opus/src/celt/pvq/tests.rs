use super::*;
use crate::range::encoder::Encoder;

/// V(n, k), the number of codewords, straight from the recursion.
fn naive(n: usize, k: usize) -> u64 {
    match (n, k) {
        (_, 0) => 1,
        (0, _) => 0,
        _ => naive(n - 1, k) + naive(n, k - 1) + naive(n - 1, k - 1),
    }
}

#[test]
fn every_index_decodes_to_its_own_codeword() {
    for (n, k) in [(2, 1), (2, 3), (3, 2), (4, 4), (5, 3), (8, 2)] {
        let count = naive(n, k);
        assert_eq!(u64::from(v(n, k)), count);
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..count as u32 {
            let mut enc = Encoder::new(16);
            enc.uint(i, count as u32);
            let (frame, _) = enc.done();
            let mut rd = RangeDecoder::new(&frame);
            let mut y = vec![0; n];
            assert!(decode_pulses(&mut rd, &mut y, k));
            assert_eq!(
                y.iter().map(|v| v.unsigned_abs() as usize).sum::<usize>(),
                k
            );
            assert!(seen.insert(y), "n {n} k {k} index {i}: a codeword twice");
        }
    }
}

#[test]
fn index_0_puts_every_pulse_first() {
    // 4.3.4.2's ordering starts with all the pulses, positive, on the first dimension.
    let mut enc = Encoder::new(16);
    enc.uint(0, 18);
    let (frame, _) = enc.done();
    let mut y = vec![0; 3];
    decode_pulses(&mut RangeDecoder::new(&frame), &mut y, 2);
    assert_eq!(y, [2, 0, 0]);
}

#[test]
fn a_shape_has_unit_norm_times_its_gain() {
    let mut x = vec![3.0, -4.0, 0.0];
    renormalise(&mut x, 2.0);
    let norm: f32 = x.iter().map(|v| v * v).sum::<f32>().sqrt();
    assert!((norm - 2.0).abs() < 1e-5);
}

#[test]
fn spreading_rotations_keep_the_norm_and_undo() {
    let original: Vec<f32> = (0..16).map(|i| (i as f32 * 0.7).sin()).collect();
    let mut x = original.clone();
    rotate(&mut x, 1, 2, 3, 2);
    assert_ne!(x, original);
    rotate(&mut x, -1, 2, 3, 2);
    for (a, b) in x.iter().zip(&original) {
        assert!((a - b).abs() < 1e-5);
    }
}

#[test]
fn collapse_masks_mark_blocks_with_pulses() {
    assert_eq!(collapse_mask(&[1, 0, 0, 0, 0, 0, 0, 2], 4), 0b1001);
    assert_eq!(collapse_mask(&[0, 0], 1), 1);
}

#[test]
fn the_walk_matches_its_plain_twin() {
    // Every index of the small codebooks, and four thousand spread over each larger one with
    // the last, for up to 40 dimensions and 40 pulses.
    let mut checked = 0u64;
    for n in 1..=40 {
        for k in 0..=40 {
            let Some(total) = codewords(n, k) else {
                continue;
            };
            let step = u64::from(total / 4096).max(1);
            let indices = (0..u64::from(total)).step_by(step as usize);
            for i in indices.chain([u64::from(total) - 1]) {
                let i = i as u32;
                let (mut fast, mut plain) = (vec![0; n], vec![0; n]);
                pulses(&mut fast, k, i);
                pulses_plainly(&mut plain, k, i);
                assert_eq!(fast, plain, "n {n} k {k} index {i}");
                checked += 1;
            }
        }
    }
    assert!(checked > 1_000_000, "{checked}");
}

/// `exp_rotation1` as the reference writes it: each pair in turn, forwards then backwards.
fn rotate_pairs_in_turn(x: &mut [f32], stride: usize, c: f32, s: f32) {
    let len = x.len();
    for i in 0..len.saturating_sub(stride) {
        let (x1, x2) = (x[i], x[i + stride]);
        x[i + stride] = c * x2 + s * x1;
        x[i] = c * x1 - s * x2;
    }
    for i in (0..len.saturating_sub(2 * stride)).rev() {
        let (x1, x2) = (x[i], x[i + stride]);
        x[i + stride] = c * x2 + s * x1;
        x[i] = c * x1 - s * x2;
    }
}

#[test]
fn rotation_passes_match_the_pairs_in_turn() {
    let (c, s) = (0.8f32, 0.6f32);
    for len in 1..60 {
        for stride in 1..9 {
            let original: Vec<f32> = (0..len).map(|i| ((i * 37) % 11) as f32 - 5.3).collect();
            let (mut fast, mut plain) = (original.clone(), original);
            rotate_pairs::<false>(&mut fast, stride, c, s);
            rotate_pairs_in_turn(&mut plain, stride, c, s);
            let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(&fast), bits(&plain), "length {len}, stride {stride}");
        }
    }
}
