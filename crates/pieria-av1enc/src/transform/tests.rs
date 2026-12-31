use super::{Row, idct, inverse_1d, inverse_2d};
use crate::tables::tx_type;

#[test]
fn a_dc_coefficient_spreads_evenly() {
    // cos128(32) = 2896: a lone DC term of the inverse DCT comes out as DC · 2896 / 4096 at
    // every point, for every size.
    for n in 2..=5 {
        let mut t: Row = [0; 32];
        t[0] = 4096;
        idct(&mut t, n, 24, &mut true);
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
                    inverse_1d(&mut t, n, adst, 40, &mut true);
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
    assert!(inverse_2d(&dequant, 0, tx_type::DCT_DCT, 8, &mut residual));
    assert_eq!(residual, [2; 16]);
}

#[test]
fn values_out_of_the_required_ranges_are_reported() {
    // 10 bits: rows clamp to 16 bits on their way to the columns. Rows of +, 0, - and + full
    // scale make a column whose ADST4 `b7 = T[0] - T[2] + T[3]` is 98302, past the 16 bits
    // 7.13.2.6 requires of it.
    let mut dequant = [0; 16];
    dequant[0] = 100_000;
    dequant[8] = -100_000;
    dequant[12] = 100_000;
    let mut residual = [0; 16];
    assert!(!inverse_2d(
        &dequant,
        0,
        tx_type::ADST_DCT,
        10,
        &mut residual
    ));
    // A butterfly's result past 16 bits: coefficients 0 and 2 of a 4-point DCT meet in its
    // first butterfly, whose sum (32767 + 32767) · 2896 / 4096 is past 46000.
    let mut t: Row = [0; 32];
    t[0] = 32_767;
    t[2] = 32_767;
    let mut ok = true;
    idct(&mut t, 2, 16, &mut ok);
    assert!(!ok);
    // Ordinary coefficients stay in range.
    let mut dequant = [0; 16];
    dequant[0] = 4000;
    dequant[5] = -1200;
    assert!(inverse_2d(
        &dequant,
        0,
        tx_type::ADST_ADST,
        10,
        &mut residual
    ));
}

#[test]
fn a_first_coefficient_alone_gives_what_the_whole_transform_does() {
    use super::{inverse_2d_alone, inverse_2d_single};
    for bit_depth in [8u8, 10] {
        let limit = 1i32 << (bit_depth + 7);
        for tx in 0..4usize {
            let w = 4usize << tx;
            let mut firsts = vec![0, 1, -1, 2, 7, -8, 100, -1000, limit - 1, -limit];
            firsts.extend((0..200).map(|i| (i * 7919 % (2 * limit)) - limit));
            for first in firsts {
                let mut dequant = vec![0; w * w];
                dequant[0] = first;
                let (mut whole, mut alone) = (vec![3; w * w], vec![5; w * w]);
                let ok = inverse_2d_single(&dequant, tx, 0, bit_depth, &mut whole);
                assert_eq!(inverse_2d_alone(first, tx, bit_depth, &mut alone), ok);
                assert!(!ok || whole == alone, "{bit_depth} {tx} {first}");
            }
        }
    }
    assert!(!inverse_2d_alone(5, 1, 8, &mut [0; 63]));
}
