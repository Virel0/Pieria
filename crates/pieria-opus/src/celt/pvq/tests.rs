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
