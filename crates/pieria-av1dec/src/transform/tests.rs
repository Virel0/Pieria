use super::*;
use crate::consts::tx;

/// The inverse DCT of `1 << n` entries in floating point: what the butterflies approximate.
fn reference_dct(input: &[i32]) -> Vec<f64> {
    let n = input.len() as f64;
    (0..input.len())
        .map(|i| {
            input
                .iter()
                .enumerate()
                .map(|(k, &c)| {
                    let scale = if k == 0 { (0.5f64).sqrt() } else { 1.0 };
                    f64::from(c)
                        * scale
                        * ((2.0 * i as f64 + 1.0) * k as f64 * std::f64::consts::PI / (2.0 * n))
                            .cos()
                })
                .sum::<f64>()
        })
        .collect()
}

#[test]
fn the_dct_butterflies_follow_the_cosine_transform() {
    for n in 2..=6u32 {
        let size = 1usize << n;
        for seed in 0..8u32 {
            let input: Vec<i32> = (0..size)
                .map(|i| {
                    ((i as u32)
                        .wrapping_mul(2_654_435_761)
                        .wrapping_add(seed * 40_503)
                        >> 20) as i32
                        % 2001
                        - 1000
                })
                .collect();
            let mut row: Row = [0; 64];
            row[..size].copy_from_slice(&input);
            dct::inverse(&mut row, n, 31);
            let want = reference_dct(&input);
            for (i, (&got, want)) in row.iter().zip(&want).enumerate() {
                assert!(
                    (f64::from(got) - want).abs() < f64::from(2 * n),
                    "n {n} entry {i}: {got} against {want}"
                );
            }
        }
    }
}

#[test]
fn a_dc_coefficient_spreads_evenly() {
    let tr = Transform {
        tx_size: tx::T8X8,
        tx_type: 0,
        lossless: false,
        bit_depth: 8,
    };
    let mut dequant = vec![0; 64];
    dequant[0] = 64;
    let mut residual = vec![0; 64];
    inverse_2d(&tr, &dequant, &mut residual);
    assert!(residual.iter().all(|&v| v == residual[0]));
    assert_eq!(residual[0], 1);
}

#[test]
fn the_walsh_hadamard_transform_is_exact() {
    // A flat block of 3: the forward transform of lossless coding gives one coefficient.
    let tr = Transform {
        tx_size: tx::T4X4,
        tx_type: 0,
        lossless: true,
        bit_depth: 8,
    };
    let mut dequant = vec![0; 16];
    dequant[0] = 3 * 4 * 4;
    let mut residual = vec![0; 16];
    inverse_2d(&tr, &dequant, &mut residual);
    assert_eq!(residual, vec![3; 16]);
}

#[test]
fn the_identity_transform_scales_only() {
    let tr = Transform {
        tx_size: tx::T8X8,
        tx_type: crate::consts::txtype::IDTX,
        lossless: false,
        bit_depth: 8,
    };
    let mut dequant = vec![0; 64];
    dequant[9] = 80;
    let mut residual = vec![0; 64];
    inverse_2d(&tr, &dequant, &mut residual);
    // Twice by rows (shift 1), twice by columns (shift 4).
    assert_eq!(residual[9], 80 * 2 / 2 * 2 / 16);
    assert_eq!(residual.iter().filter(|&&v| v != 0).count(), 1);
}
