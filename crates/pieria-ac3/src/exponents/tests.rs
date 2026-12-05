use super::*;
use crate::bits::PADDING;

/// Packs 7-bit groups into bytes, padded.
fn groups(codes: &[u32]) -> Vec<u8> {
    let mut bits = Vec::new();
    for &c in codes {
        bits.extend((0..7).rev().map(|i| (c >> i) & 1));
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

#[test]
fn d15_steps_bin_by_bin() {
    // Differences +2, 0, −1 then −2, −2, +1: 25·4 + 5·2 + 1 and 25·0 + 5·0 + 3.
    let data = groups(&[111, 3]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let mut out = [0u8; 6];
    decode(&mut r, 10, 2, 1, &mut out).unwrap();
    assert_eq!(out, [12, 12, 11, 9, 7, 8]);
}

#[test]
fn d25_and_d45_repeat_each_exponent() {
    let data = groups(&[111]);
    let mut out = [0u8; 6];
    decode(&mut Bits::new(&data, 1), 10, 1, 2, &mut out).unwrap();
    assert_eq!(out, [12, 12, 12, 12, 11, 11]);
    let mut out = [0u8; 12];
    decode(&mut Bits::new(&data, 1), 10, 1, 4, &mut out).unwrap();
    assert_eq!(out, [12, 12, 12, 12, 12, 12, 12, 12, 11, 11, 11, 11]);
}

#[test]
fn refuses_what_cant_be() {
    let data = groups(&[125]);
    let mut out = [0u8; 3];
    assert!(decode(&mut Bits::new(&data, 1), 10, 1, 1, &mut out).is_err());
    // −2, −2, −2 from 4 goes below zero; +2 three times from 20 goes past 24.
    let data = groups(&[0]);
    assert!(decode(&mut Bits::new(&data, 1), 4, 1, 1, &mut out).is_err());
    let data = groups(&[124]);
    assert!(decode(&mut Bits::new(&data, 1), 20, 1, 1, &mut out).is_err());
    let mut short = [0u8; 2];
    assert!(decode(&mut Bits::new(&data, 1), 0, 1, 1, &mut short).is_err());
}

#[test]
fn group_counts_cover_the_bins() {
    // A coupled channel ends where coupling starts, 37 + 12 · cplbegf: every strategy fills it.
    for begf in 0..16 {
        let end = 37 + 12 * begf;
        for size in [1, 2, 4] {
            assert_eq!(1 + channel_groups(end, size) * 3 * size, end);
        }
    }
    // An uncoupled one ends at 37 + 3 · (chbwcod + 12), and may fill past it, up to 253.
    for code in 0..=60 {
        let end = 37 + 3 * (code + 12);
        for size in [1, 2, 4] {
            let filled = 1 + channel_groups(end, size) * 3 * size;
            assert!(filled >= end && filled <= 253, "{code} {size}");
        }
    }
}
