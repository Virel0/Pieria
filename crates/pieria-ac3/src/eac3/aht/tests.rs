#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::bits::PADDING;

/// Packs `(value, bits)` fields most significant bit first, then the reader's padding.
fn pack(fields: &[(u32, u32)]) -> Vec<u8> {
    let mut bits = Vec::new();
    for &(value, n) in fields {
        bits.extend((0..n).rev().map(|i| value >> i & 1 == 1));
    }
    bits.resize(bits.len().div_ceil(8) * 8, false);
    let mut bytes: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0, |b, &v| b << 1 | u8::from(v)))
        .collect();
    bytes.extend_from_slice(&[0; PADDING]);
    bytes
}

/// A set whose bins `0..baps.len()` have the high-efficiency pointers `baps`.
fn set(baps: &[u8]) -> Set {
    let mut set = Set::default();
    set.bap[..baps.len()].copy_from_slice(baps);
    (set.start, set.end) = (0, baps.len());
    set
}

/// The six AHT coefficients that make `planes`' bin `bin`, by the forward DCT: the IDCT's
/// matrix times its transpose is 6 times the identity.
fn coefficients_of(planes: &Planes, bin: usize) -> [f32; 6] {
    let m = idct();
    std::array::from_fn(|j| (0..6).map(|b| m[b][j] * planes[b][bin]).sum::<f32>() / 6.0)
}

#[test]
fn the_tables_are_those_of_the_specification() {
    // Table E.2.1: the first eight addresses map to themselves, 63 to 19.
    assert_eq!(HEBAP[..8], [0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!((HEBAP[8], HEBAP[11], HEBAP[12], HEBAP[63]), (8, 8, 9, 19));
    assert!(HEBAP.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(HEBAP.iter().filter(|&&h| h == 18).count(), 8);
    // Tables E.3.1 to E.3.7: 2^bits vectors of six each; first and last rows as printed.
    for (hebap, &bits) in (1..=7).zip(&VQ_BITS) {
        assert_eq!(vectors(hebap).len(), 6 << bits, "hebap {hebap}");
    }
    assert_eq!(
        vectors(1)[..6],
        [0x1bff, 0x1283, 0x0452, 0x10ad, 0x28ac, 0x12d4]
    );
    assert_eq!(
        vectors(2)[42..],
        [0x0ea9, 0xfbd6, 0x10bb, 0xf365, 0x3e38, 0x27ca]
    );
    assert_eq!(
        vectors(3)[90..],
        [0xaa0d, 0xe6b4, 0x1f26, 0x0288, 0x0806, 0xfeb5]
    );
    assert_eq!(
        vectors(4)[..6],
        [0x5903, 0x15c0, 0xe9e6, 0xff64, 0xfe06, 0xffdf]
    );
    assert_eq!(
        vectors(4)[186..],
        [0x1e6c, 0x05b6, 0x47db, 0x3bc0, 0xc26d, 0xfb95]
    );
    assert_eq!(
        vectors(5)[..6],
        [0xf2be, 0xb2ee, 0x0b93, 0x2576, 0x1234, 0x4cd9]
    );
    // Sums over every value, as a check that no row was lost or garbled since they were
    // taken from the specification's text.
    let sums: Vec<i64> = (1..=7)
        .map(|h| vectors(h).iter().map(|&v| i64::from(v as i16)).sum())
        .collect();
    assert_eq!(sums, SUMS);
}

/// The sums of tables E.3.1 to E.3.7, as signed values.
const SUMS: [i64; 7] = [3393, -3230, 7998, -26584, -147342, 383917, 380749];

#[test]
fn scalar_mantissas_follow_tables_e_2_5_and_e_2_6() {
    // No gain: m bits remapped to a symmetric quantizer of 2^m − 1 levels, so the largest
    // code gives (2^(m−1) − 1) · 2/(2^m − 1).
    for hebap in 8..=19u8 {
        let m = GAQ_BITS[usize::from(hebap) - 8];
        let top = (1u32 << (m - 1)) - 1;
        let data = pack(&[(top, m), (1, m)]);
        let mut r = Bits::new(&data, data.len() - PADDING);
        let want = top as f32 * 2.0 / ((1u32 << m) - 1) as f32;
        let tolerance = if hebap == 19 { 1e-4 } else { 4e-5 };
        assert!(
            (scalar(&mut r, hebap, 1).unwrap() - want).abs() < tolerance,
            "{hebap}"
        );
        let one = 2.0 / ((1u32 << m) - 1) as f32;
        assert!(
            (scalar(&mut r, hebap, 1).unwrap() - one).abs() < tolerance,
            "{hebap}"
        );
    }
    // hebap 8 (m = 3), gain 2: small codes of 2 bits, divided by 2; the tag 10 then a large
    // code of 2 bits, remapped to ±0.5 and ±0.83 (step 1/(2^2 − 1)).
    let data = pack(&[(1, 2), (3, 2), (2, 2), (1, 2), (2, 2), (2, 2), (0, 2)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let got: Vec<f32> = (0..5).map(|_| scalar(&mut r, 8, 2).unwrap()).collect();
    let want = [0.25, -0.25, 5.0 / 6.0, -5.0 / 6.0, 0.0];
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 1e-4, "{got:?}");
    }
    let data = pack(&[(2, 2), (3, 2)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    assert!((scalar(&mut r, 8, 2).unwrap() + 0.5).abs() < 1e-4);
    // hebap 9 (m = 4), gain 4: small codes of 2 bits divided by 4; the tag, then 4 bits.
    let data = pack(&[(1, 2), (2, 2), (7, 4), (2, 2), (0, 4)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    assert!((scalar(&mut r, 9, 4).unwrap() - 0.125).abs() < 1e-6);
    // Large: x = 7/8, y = x + a·x + b with a = 0xe666 and b = 0x2000.
    let large = 0.875 + fraction(0xe666) * 0.875 + 0.25;
    assert!((scalar(&mut r, 9, 4).unwrap() - large).abs() < 1e-6);
    assert!((scalar(&mut r, 9, 4).unwrap() - 0.25).abs() < 1e-6);
}

#[test]
fn gains_are_read_for_the_bins_that_take_them() {
    let baps = [8, 3, 11, 12, 16, 17, 9];
    // gaqmod 1: bins with pointers 8 to 11 take a bit each, 1 for a gain of 2.
    let data = pack(&[(1, 2), (1, 1), (0, 1), (1, 1)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    assert_eq!(gains(&mut r, &baps).unwrap()[..7], [2, 1, 1, 1, 1, 1, 2]);
    assert_eq!(r.position(), 5);
    // gaqmod 2: pointers 8 to 16, 1 for a gain of 4.
    let data = pack(&[(2, 2), (1, 1), (0, 1), (1, 1), (1, 1), (0, 1)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    assert_eq!(gains(&mut r, &baps).unwrap()[..7], [4, 1, 1, 4, 4, 1, 1]);
    // gaqmod 3: three gains in each 5-bit code, 9·M1 + 3·M2 + M3, 0 to 2 for 1, 2 and 4.
    let data = pack(&[(3, 2), (9 * 2 + 1, 5), (2 * 9, 5)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    assert_eq!(gains(&mut r, &baps).unwrap()[..7], [4, 1, 1, 2, 4, 1, 1]);
    // A code past 26 is refused; gaqmod 0 reads nothing more.
    let data = pack(&[(3, 2), (27, 5)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    assert!(matches!(gains(&mut r, &baps), Err(Error::Invalid { .. })));
    let data = pack(&[(0, 2)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    assert_eq!(gains(&mut r, &baps).unwrap(), [1; BINS]);
    assert_eq!(r.position(), 2);
}

#[test]
fn the_inverse_dct_is_e_2_4_5s() {
    let m = idct();
    // C(m) = √2 Σ R_j X(j) cos(j(2m + 1)π/12): a constant from X(0) alone, √2·(1/√2) = 1.
    assert!(m.iter().all(|row| (row[0] - 1.0).abs() < 1e-6));
    assert!(
        (m[0][1] - std::f32::consts::SQRT_2 * (std::f32::consts::PI / 12.0).cos()).abs() < 1e-6
    );
    for a in 0..6 {
        for b in 0..6 {
            let dot: f32 = (0..6).map(|k| m[k][a] * m[k][b]).sum();
            let want = if a == b { 6.0 } else { 0.0 };
            assert!((dot - want).abs() < 1e-5, "{a} {b}: {dot}");
        }
    }
}

#[test]
fn reads_vectors_and_scalars_into_six_blocks() {
    // Bin 0: hebap 4, vector 3; bin 1: nothing; bin 2: hebap 8 without gains, six codes.
    let codes = [3u32, 1, 0, 7, 2, 6];
    let mut fields = vec![(0, 2), (3, 5)];
    fields.extend(codes.iter().map(|&c| (c, 3)));
    let data = pack(&fields);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let mut planes = [[0.0; BINS]; BLOCKS];
    read(&mut r, &set(&[4, 0, 8]), &mut planes).unwrap();
    assert_eq!(
        r.position(),
        fields.iter().map(|f| f.1 as usize).sum::<usize>()
    );
    let vector = coefficients_of(&planes, 0);
    for (got, &want) in vector.iter().zip(&vq::HEBAP_4[18..24]) {
        assert!((got - fraction(want)).abs() < 1e-5);
    }
    assert!(planes.iter().all(|p| p[1] == 0.0));
    let scalars = coefficients_of(&planes, 2);
    for (got, &code) in scalars.iter().zip(&codes) {
        let x = signed(code, 3);
        assert!((got - x * 8.0 / 7.0).abs() < 1e-4, "{scalars:?}");
    }
}

#[test]
fn coefficients_scale_by_exponents_and_dither_empty_bins() {
    let mut s = set(&[5, 0, 9]);
    s.exponents[..3].copy_from_slice(&[1, 2, 3]);
    let mut planes = [[0.0; BINS]; BLOCKS];
    planes[4][..3].copy_from_slice(&[0.5, 0.0, -0.25]);
    let mut out = [1.0; BINS];
    coefficients(&planes, &s, 4, None, &mut out);
    assert_eq!(out[..4], [0.25, 0.0, -0.03125, 0.0]);
    let mut dither = Dither::new(1);
    coefficients(&planes, &s, 4, Some(&mut dither), &mut out);
    assert_eq!((out[0], out[2]), (0.25, -0.03125));
    assert!(out[1] != 0.0 && out[1].abs() <= 0.707 / 4.0);
}
