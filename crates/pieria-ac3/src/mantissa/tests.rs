use super::*;
use crate::bits::PADDING;

/// Packs (value, bits) fields into bytes, padded.
fn pack(fields: &[(u32, u32)]) -> Vec<u8> {
    let mut bits = Vec::new();
    for &(v, n) in fields {
        bits.extend((0..n).rev().map(|i| (v >> i) & 1));
    }
    let mut bytes: Vec<u8> = bits
        .chunks(8)
        .map(|c| {
            c.iter()
                .enumerate()
                .fold(0u8, |b, (i, &v)| b | (v as u8) << (7 - i))
        })
        .collect();
    bytes.extend_from_slice(&[0; PADDING]);
    bytes
}

fn set(baps: &[u8], exponent: u8) -> Set {
    let mut set = Set::default();
    set.bap[..baps.len()].copy_from_slice(baps);
    set.exponents = [exponent; BINS];
    set.end = baps.len();
    set
}

#[test]
fn quantizer_levels_are_tables_6_19_to_6_23() {
    assert_eq!(THREE[19], [2.0 / 3.0, -2.0 / 3.0, 0.0]);
    assert_eq!(THREE[26], [2.0 / 3.0; 3]);
    assert_eq!(FIVE[0], [-0.8; 3]);
    assert_eq!(FIVE[124 - 25], [0.4, 0.8, 0.8]);
    assert_eq!(ELEVEN[120], [10.0 / 11.0; 2]);
    assert_eq!(ELEVEN[11 * 3 + 7], [-4.0 / 11.0, 4.0 / 11.0]);
    assert_eq!(SEVEN[0], -6.0 / 7.0);
    assert_eq!(SEVEN[3], 0.0);
    assert_eq!(FIFTEEN[14], 14.0 / 15.0);
    let value = |bap: usize, code: u32| {
        let q = ASYMMETRIC[bap];
        (code.wrapping_shl(q.unused) as i32).wrapping_shr(q.unused) as f32 * q.step
    };
    assert_eq!([0b10000, 0b01111].map(|c| value(6, c)), [-1.0, 15.0 / 16.0]);
    assert_eq!(value(15, 0xffff), -1.0 / 32768.0);
    assert_eq!(value(14, 0x1fff), 8191.0 / 8192.0);
}

#[test]
fn groups_span_bins_and_fill_in_order() {
    // Two 3-level mantissas, a 4-bit 15-level one, then a third 3-level one: the group of
    // three comes at the first, and the third mantissa takes its last value without a read.
    // Group 9·2 + 3·0 + 1 = 19: 2/3, −2/3, 0.
    let data = pack(&[(19, 5), (14, 4)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let mut out = [0f32; BINS];
    read(
        &mut r,
        &set(&[1, 1, 5, 1], 0),
        &mut Groups::default(),
        None,
        &mut out,
    )
    .unwrap();
    let want = [2.0 / 3.0, -2.0 / 3.0, 14.0 / 15.0, 0.0];
    assert!(
        out[..4].iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-7),
        "{:?}",
        &out[..4]
    );
    assert_eq!(r.position(), 9);
}

#[test]
fn asymmetric_mantissas_are_twos_complement_fractions_scaled_by_exponent() {
    // bap 6 is 5 bits: 0b10000 is −1; bap 15 is 16 bits: 0x4000 is 1/2.
    let data = pack(&[(0b10000, 5), (0x4000, 16)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let mut out = [0f32; BINS];
    read(
        &mut r,
        &set(&[6, 15], 3),
        &mut Groups::default(),
        None,
        &mut out,
    )
    .unwrap();
    assert_eq!(&out[..2], &[-1.0 / 8.0, 0.5 / 8.0]);
}

#[test]
fn codes_past_the_levels_are_refused() {
    for (bap, field) in [
        (1u8, (27, 5)),
        (2, (125, 7)),
        (3, (7, 3)),
        (4, (121, 7)),
        (5, (15, 4)),
    ] {
        let data = pack(&[field]);
        let mut r = Bits::new(&data, data.len() - PADDING);
        let mut out = [0f32; BINS];
        assert!(
            read(
                &mut r,
                &set(&[bap], 0),
                &mut Groups::default(),
                None,
                &mut out
            )
            .is_err()
        );
    }
}

#[test]
fn zero_bit_mantissas_are_dither_or_zero() {
    let data = pack(&[]);
    let mut out = [1f32; BINS];
    let mut r = Bits::new(&data, 0);
    read(
        &mut r,
        &set(&[0; 4], 2),
        &mut Groups::default(),
        None,
        &mut out,
    )
    .unwrap();
    assert_eq!(&out[..4], &[0.0; 4]);
    let mut dither = Dither::new(7);
    read(
        &mut r,
        &set(&[0; 200], 2),
        &mut Groups::default(),
        Some(&mut dither),
        &mut out,
    )
    .unwrap();
    assert!(out[..200].iter().all(|v| v.abs() <= 0.707 / 4.0));
    assert!(out[..200].iter().any(|&v| v > 0.1) && out[..200].iter().any(|&v| v < -0.1));
    // The same seed gives the same values.
    let mut again = [0f32; BINS];
    let mut dither = Dither::new(7);
    read(
        &mut r,
        &set(&[0; 200], 2),
        &mut Groups::default(),
        Some(&mut dither),
        &mut again,
    )
    .unwrap();
    assert_eq!(out[..200], again[..200]);
}
