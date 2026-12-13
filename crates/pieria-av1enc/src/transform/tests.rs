use super::{Row, idct, inverse_1d, inverse_2d};
use crate::tables::tx_type;

#[test]
fn a_dc_coefficient_spreads_evenly() {
    // cos128(32) = 2896: a lone DC term of the inverse DCT comes out as DC · 2896 / 4096 at
    // every point, for every size.
    for n in 2..=5 {
        let mut t: Row = [0; 32];
        t[0] = 4096;
        idct(&mut t, n, 24);
        assert!(
            t[..1 << n].iter().all(|&v| v == 2896),
            "n {n}: {:?}",
            &t[..1 << n]
        );
    }
}

#[test]
fn the_1d_transforms_are_orthogonal_up_to_rounding() {
    for n in 2..=5u32 {
        for adst in [false, true] {
            if adst && n == 5 {
                continue;
            }
            let size = 1 << n;
            let vectors: Vec<Vec<f64>> = (0..size)
                .map(|k| {
                    let mut t: Row = [0; 32];
                    t[k] = 1 << 16;
                    inverse_1d(&mut t, n, adst, 40);
                    t[..size].iter().map(|&v| f64::from(v) / 65536.0).collect()
                })
                .collect();
            for a in 0..size {
                for b in 0..size {
                    let dot: f64 = vectors[a].iter().zip(&vectors[b]).map(|(x, y)| x * y).sum();
                    if a == b {
                        assert!(
                            (dot - size as f64 / 2.0).abs() < 0.01 * size as f64,
                            "{n} {adst} {a}: {dot}"
                        );
                    } else {
                        assert!(dot.abs() < 0.002 * size as f64, "{n} {adst} {a} {b}: {dot}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_2d_dc_term_reconstructs_a_flat_block() {
    // A 4x4 DCT_DCT block with only Dequant[0][0] = 64: rows give 64 · 2896 / 4096 = 45 in
    // the first row, no row shift for 4x4; columns give 45 · 2896 / 4096 = 32 everywhere, and
    // Round2(32, 4) = 2.
    let mut dequant = [0; 16];
    dequant[0] = 64;
    let mut residual = [0; 16];
    inverse_2d(&dequant, 0, tx_type::DCT_DCT, 8, &mut residual);
    assert_eq!(residual, [2; 16]);
}
