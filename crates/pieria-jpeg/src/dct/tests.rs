use super::*;

/// The DCT by A.3.3's formula, term by term, in double precision.
fn by_definition(block: &[u8; 64]) -> [f64; 64] {
    let c = |u: usize| {
        if u == 0 {
            std::f64::consts::FRAC_1_SQRT_2
        } else {
            1.0
        }
    };
    let mut out = [0.0; 64];
    for v in 0..8 {
        for u in 0..8 {
            let mut sum = 0.0;
            for y in 0..8 {
                for x in 0..8 {
                    let s = f64::from(block[y * 8 + x]) - 128.0;
                    let cx = (((2 * x + 1) * u) as f64 * std::f64::consts::PI / 16.0).cos();
                    let cy = (((2 * y + 1) * v) as f64 * std::f64::consts::PI / 16.0).cos();
                    sum += s * cx * cy;
                }
            }
            out[v * 8 + u] = c(u) * c(v) * sum / 4.0;
        }
    }
    out
}

#[test]
fn matches_the_definition() {
    let mut block = [0_u8; 64];
    for (i, s) in block.iter_mut().enumerate() {
        *s = ((i * 37 + i * i * 11) % 256) as u8;
    }
    let ones = [1_u8; 64];
    let got = quantized(&block, &ones);
    let want = by_definition(&block);
    for (g, w) in got.iter().zip(want) {
        assert!((f64::from(*g) - w).abs() <= 0.5 + 1e-3, "{g} against {w}");
    }
}

#[test]
fn a_flat_block_has_only_its_average() {
    let block = [200_u8; 64];
    let got = quantized(&block, &[1; 64]);
    // (200 − 128) × 8, the DC of a flat block.
    assert_eq!(got[0], 576);
    assert!(got[1..].iter().all(|&c| c == 0));
    let mut steps = [1_u8; 64];
    steps[0] = 16;
    assert_eq!(quantized(&block, &steps)[0], 36);
    let black = quantized(&[0; 64], &[1; 64]);
    assert_eq!(black[0], -1024);
}
