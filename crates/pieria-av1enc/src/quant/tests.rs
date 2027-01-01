use super::{Quantizer, chroma_delta, end_of_block};

#[test]
fn the_steps_come_from_the_lookups() {
    // Dc_Qlookup[0][0] and Ac_Qlookup[0][0] are 4, and the 10-bit tables start at 4 too.
    let q = Quantizer::new(8, 0);
    assert_eq!((q.dc, q.ac), (4, 4));
    let q = Quantizer::new(8, 255);
    assert_eq!((q.dc, q.ac), (1336, 1828));
    let q = Quantizer::new(10, 255);
    assert_eq!((q.dc, q.ac), (5347, 7312));
}

#[test]
fn dequantization_follows_7_12_3() {
    let q = Quantizer::new(8, 100);
    let mut out = [0; 4];
    q.dequantize(&[3, -2, 0, 1], 0, &mut out);
    assert_eq!(out, [3 * q.dc, -2 * q.ac, 0, q.ac]);
    // 32 × 32 halves, truncating towards zero.
    q.dequantize(&[3, -3, 0, 1], 3, &mut out);
    assert_eq!(out, [3 * q.dc / 2, -(3 * q.ac / 2), 0, q.ac / 2]);
}

#[test]
fn quantization_inverts_dequantization_for_exact_multiples() {
    let q = Quantizer::new(8, 60);
    let coefficients = [
        f64::from(5 * q.dc),
        -f64::from(7 * q.ac),
        0.0,
        f64::from(q.ac) * 0.1,
    ];
    let mut levels = [0; 4];
    q.quantize(&coefficients, 0, &mut levels);
    assert_eq!(levels, [5, -7, 0, 0]);
}

#[test]
fn end_of_block_follows_the_scan() {
    let mut levels = [0; 16];
    assert_eq!(end_of_block(&levels, 0), 0);
    levels[0] = 1;
    assert_eq!(end_of_block(&levels, 0), 1);
    // Default_Scan_4x4 starts 0, 1, 4, 8: position 4 is third in scan order.
    levels[4] = -1;
    assert_eq!(end_of_block(&levels, 0), 3);
    levels[2] = 1;
    assert_eq!(end_of_block(&levels, 0), 6);
}

#[test]
fn trimming_drops_a_lone_small_level_and_keeps_a_large_one() {
    use super::trim;
    // Position 15 is last in the 4 × 4 scan: a level of 1 just over the dead zone costs more
    // than its error saving at any real lambda; a level of 4 is kept.
    let mut coefficients = [0.0; 16];
    coefficients[0] = 900.0;
    coefficients[15] = 60.0;
    let mut levels = [9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    trim(&coefficients, &mut levels, 0, 100.0, 10.0);
    assert_eq!(levels[15], 0);
    assert_eq!(levels[0], 9, "DC is never trimmed");
    coefficients[15] = 400.0;
    let mut levels = [9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4];
    trim(&coefficients, &mut levels, 0, 100.0, 10.0);
    assert_eq!(levels[15], 4);
}

/// Numbers from a fixed seed, 0 to `below - 1`.
fn random(state: &mut u64, below: u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 33) % below
}

#[test]
fn trimmed_levels_are_those_quantized_then_trimmed() {
    use super::trim;
    let mut state = 17;
    for (depth, qindex) in [(8, 1), (8, 40), (8, 120), (8, 255), (10, 90), (10, 255)] {
        let q = Quantizer::new(depth, qindex);
        for tx in 0..4 {
            let n = (4usize << tx) * (4 << tx);
            let step = f64::from(q.ac) / if tx >= 3 { 2.0 } else { 1.0 };
            for (round, reach) in [0.4, 1.0, 1.4, 3.0, 40.0, 1e5].into_iter().enumerate() {
                for lambda in [0.0, 0.01, 0.12, 0.5] {
                    let lambda = lambda * f64::from(q.ac).powi(2) / 64.0;
                    let coefficients: Vec<f64> = (0..n)
                        .map(|i| {
                            let share = random(&mut state, 1 << 30) as f64 / f64::from(1 << 29);
                            // Nothing in the last rows for some, so that blocks end early.
                            let held = i < n / (1 + round % 3);
                            f64::from(u8::from(held)) * (share - 1.0) * reach * step
                        })
                        .collect();
                    let mut expected = vec![0; n];
                    q.quantize(&coefficients, tx, &mut expected);
                    trim(&coefficients, &mut expected, tx, step, lambda);
                    let mut levels = vec![5; n];
                    let eob = q.quantize_trimmed(&coefficients, tx, lambda, &mut levels);
                    assert_eq!(levels, expected, "{depth} {qindex} {tx} {reach} {lambda}");
                    assert_eq!(eob, end_of_block(&expected, tx));
                }
            }
        }
    }
}

#[test]
fn small_levels_dequantize_as_any_do() {
    let mut state = 23;
    for (depth, qindex) in [(8, 0), (8, 100), (8, 255), (10, 200), (10, 255)] {
        let q = Quantizer::new(depth, qindex);
        for tx in 0..4 {
            let n = (4usize << tx) * (4 << tx);
            // Within 16 bits, at their ends, and past them.
            for reach in [3, 1000, 32_767, 32_768, 1 << 20] {
                let mut levels: Vec<i32> = (0..n)
                    .map(|_| random(&mut state, 2 * reach + 1) as i32 - reach as i32)
                    .collect();
                levels[n - 1] = -(reach as i32);
                levels[n / 2] = reach as i32;
                let (mut out, mut expected) = (vec![1; n], vec![2; n]);
                q.dequantize(&levels, tx, &mut out);
                q.dequantize_any(&levels, tx, &mut expected);
                assert_eq!(out, expected, "{depth} {qindex} {tx} {reach}");
            }
        }
    }
}

#[test]
fn the_table_of_bits_holds_what_is_counted() {
    use super::{LEVEL_BITS, estimate_bits, level_bits};
    assert_eq!(level_bits(2).to_bits(), 3.4f64.to_bits());
    assert_eq!(level_bits(3), 4.2);
    assert_eq!(level_bits(6), 8.2);
    assert_eq!(LEVEL_BITS[255].to_bits(), level_bits(255).to_bits());
    let mut levels = [0; 16];
    assert_eq!(estimate_bits(&levels, 0, 0), 1.0);
    // Default_Scan_4x4 starts 0, 1, 4: levels past the table's end are counted too.
    levels[0] = -300;
    levels[4] = 1;
    let bits = 2.0 + 3f64.log2() + (4.2 + 2.0 * 298f64.log2()) + 0.6 + 2.2;
    assert_eq!(estimate_bits(&levels, 0, 3), bits);
}

#[test]
fn only_the_rows_that_can_hold_a_level_need_quantizing() {
    let mut state = 77;
    for (depth, qindex) in [(8, 40), (8, 180), (10, 120)] {
        let quantizer = Quantizer::new(depth, qindex);
        for tx in 0..4usize {
            let n = (4usize << tx) * (4usize << tx);
            for scale in [20, 60, 200, 900] {
                let low = random(&mut state, 4) as usize;
                let coefficients: Vec<f64> = (0..n)
                    .map(|_| random(&mut state, 2 * scale) as f64 - scale as f64)
                    .collect();
                // Now and then only the first rows hold anything large.
                let coefficients: Vec<f64> = coefficients
                    .iter()
                    .enumerate()
                    .map(|(i, &x)| {
                        if low > 0 && i >= low * (4 << tx) {
                            x / 64.0
                        } else {
                            x
                        }
                    })
                    .collect();
                let mut levels = vec![0; n];
                quantizer.quantize(&coefficients, tx, &mut levels);
                let none = levels.iter().all(|&l| l == 0);
                let end = quantizer.quantize_trimmed(&coefficients, tx, 50.0, &mut levels);
                assert!(!none || end == 0);
                // Only the rows up to the last that can hold a level are gone through.
                let used = quantizer.extent(&coefficients, tx);
                assert_eq!(used == 0, none);
                let mut some = vec![0; n];
                let first = quantizer.quantize_first(&coefficients, (tx, used), 50.0, &mut some);
                assert_eq!((first, &some), (end, &levels), "{tx} {scale}");
            }
        }
    }
}

#[test]
fn only_the_live_preset_codes_chroma_finer_and_never_without_loss() {
    for qindex in 0..=255u8 {
        assert_eq!(chroma_delta(qindex, false), 0);
        let delta = chroma_delta(qindex, true);
        // Within the 7 bits of su( 7 ), and an index that isn't 0 stays so.
        assert!((-63..=0).contains(&delta));
        assert!(i32::from(qindex) + delta >= i32::from(qindex.min(1)));
        for depth in [8, 10] {
            let [luma, chroma] = Quantizer::live(depth, qindex);
            let plain = Quantizer::new(depth, qindex);
            assert_eq!((luma.dc(), luma.ac()), (plain.dc(), plain.ac()));
            let finer = Quantizer::new(depth, (i32::from(qindex) + delta) as u8);
            assert_eq!((chroma.dc(), chroma.ac()), (finer.dc(), finer.ac()));
        }
    }
    assert_eq!(
        [1, 2, 26, 27, 255].map(|q| chroma_delta(q, true)),
        [0, -1, -25, -25, -25]
    );
}
