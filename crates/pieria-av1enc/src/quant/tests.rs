use super::{Quantizer, end_of_block};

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
