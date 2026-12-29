use super::*;

/// The inverse transform as 8.6.4.2 writes it, sum by sum.
fn plain_inverse(n: usize, depth: u32, block: &[i16]) -> Vec<i16> {
    let m = |k: usize, i: usize| i64::from(DCT[k * 32 / n][i]);
    let mut first = vec![0i64; n * n];
    for x in 0..n {
        for y in 0..n {
            let sum: i64 = (0..n).map(|k| m(k, y) * i64::from(block[k * n + x])).sum();
            first[y * n + x] = ((sum + 64) >> 7).clamp(-32768, 32767);
        }
    }
    let shift = 20 - depth;
    let mut out = vec![0i16; n * n];
    for y in 0..n {
        for x in 0..n {
            let sum: i64 = (0..n).map(|k| m(k, x) * first[y * n + k]).sum();
            out[y * n + x] = ((sum + (1 << (shift - 1))) >> shift) as i16;
        }
    }
    out
}

fn random(seed: &mut u64) -> i64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*seed >> 33) as i64
}

#[test]
fn the_inverse_transform_is_the_specifications() {
    let mut seed = 7;
    for n in [4, 8, 16, 32] {
        for (depth, run) in [(8, 0), (10, 1), (8, 2), (8, 3)] {
            // Sparse blocks of small levels, as streams hold, and full ones of any.
            let block: Vec<i16> = (0..n * n)
                .map(|i| match run {
                    0 | 1 => (random(&mut seed) % 512 - 256) as i16,
                    2 if i % 7 == 0 => (random(&mut seed) % 65536 - 32768) as i16,
                    3 => (random(&mut seed) % 65536 - 32768) as i16,
                    _ => 0,
                })
                .collect();
            let mut ours = block.clone();
            inverse(n, depth, &mut ours, &mut vec![0; n * n]);
            assert!(
                ours == plain_inverse(n, depth, &block),
                "{n} at {depth} bits, run {run}"
            );
        }
    }
}

#[test]
fn a_residual_comes_back_through_both_transforms() {
    let mut seed = 3;
    for n in [4, 8, 16, 32] {
        for depth in [8, 10] {
            let most = (1i64 << depth) - 1;
            let residual: Vec<i16> = (0..n * n)
                .map(|_| (random(&mut seed) % (2 * most + 1) - most) as i16)
                .collect();
            let mut block = residual.clone();
            let mut scratch = vec![0; n * n];
            forward(n, depth, &mut block, &mut scratch);
            // The finest quantiser: a step of 0.625.
            let quantiser = Quantiser {
                qp: 0,
                depth: 8,
                round: 512,
                bare: false,
            };
            if depth == 8 {
                assert!(quantiser.quantise(n, &mut block));
                quantiser.scale(n, &mut block);
            }
            inverse(n, depth, &mut block, &mut scratch);
            let worst = residual
                .iter()
                .zip(&block)
                .map(|(a, b)| (a - b).abs())
                .max();
            // Up to a few steps of the finest quantiser; the forward transform keeps fewer bits
            // of finer samples.
            let allowed = if depth == 8 { 4 } else { 16 };
            assert!(
                worst <= Some(allowed),
                "{n} at {depth} bits: off by {worst:?}"
            );
        }
    }
}

#[test]
fn a_level_scales_back_to_within_half_a_step() {
    for qp in [0, 5, 17, 30, 51, 63] {
        for n in [4usize, 32] {
            let quantiser = Quantiser {
                qp,
                depth: 8,
                round: 512,
                bare: false,
            };
            // A step is 2^(qp / 6) * 0.625 samples, 2^(15 - 8 - log2(n)) times that here.
            let step = 0.625 * 2f64.powf(f64::from(qp) / 6.0) * f64::from(1 << (7 - n.ilog2()));
            for c in [0i16, 1, -1, 37, -500, 4000, -20000, 32767] {
                let mut block = vec![c; n * n];
                quantiser.quantise(n, &mut block);
                quantiser.scale(n, &mut block);
                let off = f64::from(block[0]) - f64::from(c);
                assert!(
                    off.abs() <= step / 2.0 + 1.0,
                    "{c} at {qp}: {off} of {step}"
                );
            }
        }
    }
}

#[test]
fn rounding_towards_zero_leaves_no_level_under_its_share_of_a_step() {
    let third = Quantiser {
        qp: 30,
        depth: 8,
        round: 341,
        bare: false,
    };
    // At 30 a step is 20 samples, and 80 for the coefficients of a block of 32.
    let mut block = vec![0i16; 32 * 32];
    block[..4].copy_from_slice(&[53, 54, -53, -54]);
    assert!(third.quantise(32, &mut block));
    assert_eq!(block[..4], [0, 1, 0, -1]);
    assert!(!third.quantise(32, &mut vec![50i16; 32 * 32]));
}
