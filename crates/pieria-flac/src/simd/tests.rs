use super::*;
use crate::crc::crc16_by_table;

#[test]
fn the_powers_of_x_match_shifting_bit_by_bit() {
    // x^16 is the polynomial's low terms; x^15 and below are themselves.
    assert_eq!(power(16), 0x8005);
    assert_eq!(power(15), 0x8000);
    assert_eq!(power(0), 1);
}

#[test]
fn folding_gives_the_tables_crc_at_every_length_and_offset() {
    let data: Vec<u8> = (0..1000u32)
        .map(|i| (i * 167 + (i >> 3) * 29) as u8)
        .collect();
    let mut folded = 0;
    for start in 0..17 {
        for len in 0..600 {
            let part = &data[start..start + len];
            let want = crc16_by_table(part, 0);
            let r = fold(part, clmul_bitwise);
            let (bytes, tail) = (r.0, r.1);
            if len >= FOLD_FROM {
                assert_eq!(
                    crc16_by_table(tail, crc16_by_table(&bytes, 0)),
                    want,
                    "{start} {len}"
                );
                folded += 1;
            }
            if let Some((bytes, tail)) = fold_crc16(part) {
                assert_eq!(
                    crc16_by_table(tail, crc16_by_table(&bytes, 0)),
                    want,
                    "{start} {len}"
                );
            }
        }
    }
    assert!(folded > 0);
}

#[test]
fn folding_the_extremes() {
    for byte in [0x00, 0xFF, 0x80, 0x01] {
        for len in [64, 65, 79, 80, 127, 128, 129, 4096 + 13] {
            let data = vec![byte; len];
            let (bytes, tail) = fold(&data, clmul_bitwise);
            assert_eq!(
                crc16_by_table(tail, crc16_by_table(&bytes, 0)),
                crc16_by_table(&data, 0)
            );
        }
    }
}

/// A carry-less multiply a bit at a time: the twin of the instructions.
fn clmul_bitwise(a: u64, b: u64) -> u128 {
    (0..64)
        .filter(|i| b >> i & 1 == 1)
        .fold(0, |r, i| r ^ u128::from(a) << i)
}

#[test]
fn the_instructions_multiply_as_the_bitwise_twin_does() {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    for _ in 0..1000 {
        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let (a, b) = (x, x.rotate_left(29) ^ 0xDEAD_BEEF);
        // A 64-byte block of a and b, so folding it multiplies each by the constants.
        let mut data = [0u8; 64];
        data[..8].copy_from_slice(&a.to_be_bytes());
        data[24..32].copy_from_slice(&b.to_be_bytes());
        if let Some(got) = fold_crc16(&data) {
            assert_eq!(got, fold(&data, clmul_bitwise));
        }
    }
}

/// Far sums by the vector units against the scalar twin's exact sum, over `samples` (as many as
/// the coefficients rounded up to eight); `None` if the vector units don't take them.
fn far_both(coefficients: &[i32], depth: u32, narrow: bool, samples: &[i32]) -> Option<(i64, i64)> {
    let far = Far::new(coefficients, depth, narrow)?;
    let used = &samples[samples.len() - coefficients.len()..];
    let want = used
        .iter()
        .zip(coefficients)
        .map(|(&s, &c)| i64::from(s) * i64::from(c))
        .sum();
    let got = if far.split() {
        far.sum::<true>(samples)
    } else {
        far.sum::<false>(samples)
    };
    Some((got, want))
}

#[test]
fn far_sums_match_the_scalar_sums_wherever_they_are_taken() {
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    let mut next = |bits: u32| {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1442695040888963407);
        ((x >> (64 - bits)) as i64 - (1 << (bits - 1))) as i32
    };
    let mut taken = [0u32; 2];
    for depth in 4..=32 {
        for order in 1..=28usize {
            for precision in [4, 9, 12, 15] {
                for narrow in [false, true] {
                    let coefficients: Vec<i32> = (0..order).map(|_| next(precision)).collect();
                    let width = order.next_multiple_of(8);
                    // Noise, then the depth's extremes.
                    let noise: Vec<i32> = (0..width).map(|_| next(depth)).collect();
                    let top = ((1i64 << (depth - 1)) - 1) as i32;
                    let extremes: Vec<i32> = (0..width)
                        .map(|i| if (i + order) % 3 == 0 { -top - 1 } else { top })
                        .collect();
                    for samples in [noise, extremes] {
                        if let Some((got, want)) = far_both(&coefficients, depth, narrow, &samples)
                        {
                            assert_eq!(got, want, "{depth} {order} {precision} {narrow}");
                            taken[usize::from(depth > 16)] += 1;
                        }
                    }
                }
            }
        }
    }
    // Both ways are taken on x86-64; only split sums on aarch64.
    if cfg!(target_arch = "x86_64") {
        assert!(taken[0] > 0 && taken[1] > 0, "{taken:?}");
    }
    if cfg!(target_arch = "aarch64") {
        assert!(taken[1] > 0, "{taken:?}");
    }
}

#[test]
fn far_sums_are_refused_where_they_could_overflow() {
    // 28 coefficients of 2^14 add up to 7 times 2^16: with 16-bit samples, 2^31 and more.
    let big = vec![1 << 14; 28];
    let some = |depth, narrow| Far::new(&big, depth, narrow).map(|f| f.split());
    assert_ne!(some(16, true), Some(false));
    // Split, 24-bit samples' high parts reach 7 times 2^27, which fits; 28-bit ones', 7 times
    // 2^31, which doesn't.
    assert_eq!(some(24, false), Some(true));
    assert_eq!(some(28, false), None);
    // Past 28 bits, the high part doesn't fit 16 bits.
    assert_eq!(Far::new(&[1], 29, false).map(|f| f.split()), None);
    assert_eq!(Far::new(&[], 16, true).map(|f| f.split()), None);
    assert_eq!(Far::new(&[1 << 15], 16, true).map(|f| f.split()), None);
}
