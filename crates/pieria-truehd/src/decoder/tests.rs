//! Crafted streams, decoded as ffmpeg's decoder decoded the same streams
//! (`docs/observations/truehd-decoding.md`): how a channel's samples are coded and predicted.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use crate::craft::{self, Bits, ChannelFields, RestartFields, channel_0, filter, raw};

/// A channel with `codebook` and `lsbs`, offset `offset`, and filters where given.
fn coded(
    codebook: i64,
    lsbs: i64,
    offset: i64,
    fir: Option<Bits>,
    iir: Option<Bits>,
) -> ChannelFields {
    ChannelFields {
        fir,
        iir,
        offset: Some(offset),
        codebook,
        lsbs,
    }
}

#[test]
fn decodes_codes_without_a_codebook_centred_and_offset() {
    let values = [0, 1, 0x7F, 0x80, 0xFF, 0x10, 0x40, 0xC0];
    for (offset, expected) in [
        (0, [-128, -127, -1, 0, 127, -112, -64, 64]),
        (5, [-123, -122, 4, 5, 132, -107, -59, 69]),
    ] {
        let channel = coded(0, 8, offset, None, None);
        let raw_values: Vec<i64> = values.iter().map(|v| v - 128).collect();
        let out = channel_0(channel, None, &raw_values, 8);
        assert_eq!(out[..8], expected);
        // The second block sets the offset to 0 and codes no bits.
        assert!(out[8..].iter().all(|&s| s == 0), "{offset}");
    }
}

/// Eight samples of channel 0 as the Huffman codes `codes` of `codebook`, each followed by
/// `lsbs` bits from `low`.
fn huffman(codebook: i64, lsbs: i64, offset: i64, codes: &[&str], low: &[i64]) -> Vec<i32> {
    let head = craft::header(
        Some(8),
        None,
        None,
        None,
        &[
            Some(coded(codebook, lsbs, offset, None, None)),
            Some(raw(0)),
        ],
    );
    let mut data = Bits::default();
    for (code, l) in codes.iter().zip(low) {
        for c in code.chars() {
            data.flag(c == '1');
        }
        data.put(*l, u32::try_from(lsbs).unwrap());
    }
    let unit = craft::unit_of(&RestartFields::default(), &head, &data, 8, 0);
    craft::decode(&[unit]).unwrap()[0][..8].to_vec()
}

#[test]
fn reads_each_codebook_with_the_bits_below_and_centres_only_codebook_3() {
    let low = [0, 1, 2, 3, 0, 1, 2, 3];
    // Codes for 0, 0, 0, 0, 1, 1, 1, 1.
    let book1 = ["110", "110", "110", "110", "111", "111", "111", "111"];
    let book2 = ["11", "11", "11", "11", "011", "011", "011", "011"];
    let book3 = ["1", "1", "1", "1", "011", "011", "011", "011"];
    assert_eq!(huffman(1, 2, 0, &book1, &low), [0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(
        huffman(1, 2, 7, &book1, &low),
        [7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert_eq!(huffman(2, 2, 0, &book2, &low), [0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(huffman(3, 2, 0, &book3, &low), [-2, -1, 0, 1, 2, 3, 4, 5]);
    // Every code of a book, with no bits below: book 1's −9 to 8 in turn.
    let all = [
        "000000001",
        "00000001",
        "0000001",
        "000001",
        "00001",
        "0001",
        "001",
        "100",
    ];
    assert_eq!(
        huffman(1, 0, 0, &all, &[0; 8]),
        [-9, -8, -7, -6, -5, -4, -3, -2]
    );
    let all = [
        "101", "110", "111", "011", "0101", "01001", "010001", "0100001",
    ];
    assert_eq!(huffman(1, 0, 0, &all, &[0; 8]), [-1, 0, 1, 2, 3, 4, 5, 6]);
}

#[test]
fn refuses_the_patterns_no_codebook_has() {
    for code in ["000000000", "010000000"] {
        let head = craft::header(
            Some(8),
            None,
            None,
            None,
            &[Some(coded(1, 0, 0, None, None)), Some(raw(0))],
        );
        let mut data = Bits::default();
        for _ in 0..8 {
            for c in code.chars() {
                data.flag(c == '1');
            }
        }
        let unit = craft::unit_of(&RestartFields::default(), &head, &data, 8, 0);
        assert!(craft::decode(&[unit]).is_err(), "{code}");
    }
}

#[test]
fn steps_up_codes_by_the_quantisation_step_offset_included() {
    let values = [-2, -1, 0, 1, -2, -1, 0, 1];
    let out = channel_0(coded(0, 4, 0, None, None), Some(&[2, 0]), &values, 2);
    assert_eq!(out[..8], [-8, -4, 0, 4, -8, -4, 0, 4]);
    let out = channel_0(coded(0, 4, 3, None, None), Some(&[2, 0]), &values, 2);
    assert_eq!(out[..8], [4, 8, 12, 16, 4, 8, 12, 16]);
}

/// Channel 0's first 16 samples for `values` coded in 16 bits, with filters.
fn filtered(fir: Option<Bits>, iir: Option<Bits>, values: &[i64]) -> Vec<i32> {
    channel_0(coded(0, 16, 0, fir, iir), None, values, 16)[..16].to_vec()
}

#[test]
fn predicts_from_past_samples_rounding_down_across_blocks() {
    let impulse = [1000, 0, 0, 0, 0, 0, 0, 0];
    let half = Some(filter(&[4096], 13, None));
    assert_eq!(
        filtered(half, None, &impulse),
        [1000, 500, 250, 125, 62, 31, 15, 7, 3, 1, 0, 0, 0, 0, 0, 0]
    );
    let minus_half = Some(filter(&[-4096], 13, None));
    assert_eq!(
        filtered(minus_half, None, &impulse),
        [
            1000, -500, 250, -125, 62, -31, 15, -8, 4, -2, 1, -1, 0, 0, 0, 0
        ]
    );
    let three_quarters = Some(filter(&[3], 2, None));
    assert_eq!(
        filtered(three_quarters, None, &[7, 0, 0, 0, -7, 0, 0, 0])[..8],
        [7, 5, 3, 2, -6, -5, -4, -3]
    );
    let second = Some(filter(&[0, 4096], 13, None));
    assert_eq!(
        filtered(second, None, &impulse)[..6],
        [1000, 0, 500, 0, 250, 0]
    );
}

#[test]
fn predicts_from_past_iir_inputs_and_its_state() {
    let iir = Some(filter(&[4096], 13, None));
    assert_eq!(
        filtered(None, iir, &[1000, 0, 0, 0, 0, 0, 0, 0])[..3],
        [1000, 500, 0]
    );
    // Coefficients 1/4 and 2/4 on a state of 100 and 200, most recent first.
    let iir = Some(filter(&[1, 2], 2, Some(&[100, 200])));
    assert_eq!(filtered(None, iir, &[0; 8])[..3], [125, 50, 0]);
    let iir = Some(filter(&[1, 2], 2, Some(&[-100, 7])));
    assert_eq!(filtered(None, iir, &[0; 8])[..3], [-22, -50, 0]);
    // Both filters' sums are added before they are shifted down.
    let both = (Some(filter(&[1], 1, None)), Some(filter(&[1], 1, None)));
    assert_eq!(
        filtered(both.0, both.1, &[5, 0, 0, 0, 0, 0, 0, 0])[..5],
        [5, 5, 2, 1, 0]
    );
}

#[test]
fn rounds_predictions_to_the_quantisation_step_but_not_the_iir_input() {
    let channel = |fir: Option<Bits>| coded(0, 16, 0, fir, Some(filter(&[3], 2, None)));
    let values = [5, 3, -2, 7, 1, 0, -4, 6];
    let out = channel_0(channel(None), Some(&[1, 0]), &values, 15);
    assert_eq!(out[..12], [10, 12, -2, 10, 12, 0, -10, 4, 8, 0, 0, 0]);
    let out = channel_0(
        channel(Some(filter(&[1], 2, None))),
        Some(&[2, 0]),
        &values,
        14,
    );
    assert_eq!(out[..12], [20, 32, 8, 20, 24, 4, -20, 4, 16, 0, -4, -4]);
}

#[test]
fn refuses_filters_out_of_range() {
    let refuse = |fir: Option<Bits>, iir: Option<Bits>| {
        let head = craft::header(
            Some(8),
            None,
            None,
            None,
            &[Some(coded(0, 16, 0, fir, iir)), Some(raw(0))],
        );
        let unit = craft::unit_of(
            &RestartFields::default(),
            &head,
            &craft::codes(&[0; 8], 16),
            8,
            0,
        );
        assert!(craft::decode(&[unit]).is_err());
    };
    // A state on an FIR filter, different shifts, and more than eight coefficients in all.
    refuse(Some(filter(&[1], 1, Some(&[1]))), None);
    refuse(Some(filter(&[1], 1, None)), Some(filter(&[1], 2, None)));
    refuse(
        Some(filter(&[0; 5], 13, None)),
        Some(filter(&[0; 4], 13, None)),
    );
}

#[test]
fn defaults_after_a_restart_to_blocks_of_8_samples_of_24_bits() {
    let mut seg = craft::restart(&RestartFields::default());
    seg.append(&craft::header(None, None, None, None, &[None, None]));
    let values = [5, 100, -1, 3, 9, 1, 0, -7];
    for v in values {
        seg.put(v + (1 << 23), 24).put(v + (1 << 23), 24);
    }
    seg.flag(true);
    let out = craft::decode(&[craft::unit(&seg, true)]).unwrap();
    assert_eq!(out[0], values.map(|v| v as i32));
}

/// Two access units of `values`, each with a restart header; the second's lossless check is
/// `check`.
fn checked(values: &[i64], check: i64) -> Result<[Vec<i32>; 2], pieria_core::Error> {
    let units: Vec<Vec<u8>> = [0, check]
        .iter()
        .map(|&lossless_check| {
            let restart = RestartFields {
                lossless_check,
                ..RestartFields::default()
            };
            let head = craft::header(Some(40), None, None, None, &[Some(raw(16)), Some(raw(16))]);
            let mut data = Bits::default();
            for &v in values.iter().cycle().take(40) {
                data.put(v + (1 << 15), 16).put(1 << 15, 16);
            }
            craft::unit_of(&restart, &head, &data, 40, 0)
        })
        .collect();
    craft::decode(&units)
}

#[test]
fn checks_the_samples_since_the_last_restart() {
    // Channel 0 alone, matrix channel 0, so unrotated: ten each of 1 to 4 exclusive-or to 0.
    assert!(checked(&[1, 2, 3, 4], 0).is_ok());
    assert!(checked(&[1, 2, 3, 4], 1).is_err());
    let odd = [1, 2, 3, 4, 5, 6, 7, 1];
    // Five each of 1 to 7, which exclusive-or to 0, and five more 1s, which leave 1.
    assert!(checked(&odd, 1).is_ok());
    assert!(checked(&odd, 0).is_err());
}

#[test]
fn refuses_damage_without_panicking() {
    let head = craft::header(Some(40), None, None, None, &[Some(raw(16)), Some(raw(16))]);
    let unit = craft::unit_of(
        &RestartFields::default(),
        &head,
        &craft::codes(&[9; 80], 16),
        40,
        0,
    );
    assert!(craft::decode(std::slice::from_ref(&unit)).is_ok());
    for at in 4..unit.len() {
        let mut bad = unit.clone();
        bad[at] ^= 0x04;
        assert!(craft::decode(&[bad]).is_err(), "byte {at}");
    }
    for len in 0..unit.len() {
        let mut decoder = crate::Decoder::new();
        assert!(decoder.decode(&unit[..len]).is_err(), "{len} bytes");
    }
}

#[test]
fn drops_the_samples_the_terminator_says_were_added() {
    let head = craft::header(Some(40), None, None, None, &[Some(raw(0)), Some(raw(0))]);
    let mut seg = craft::restart(&RestartFields::default());
    seg.append(&head).flag(true);
    while !seg.0.len().is_multiple_of(16) {
        seg.flag(false);
    }
    seg.put(0x348D3, 18).flag(true).put(30, 13);
    let out = craft::decode(&[craft::unit(&seg, true)]).unwrap();
    assert_eq!(out[0].len(), 10);
}

#[test]
fn checks_a_restart_headers_crc_before_its_sync_word() {
    // Sync word 0x31EC, a substream kind not decoded: refused, but only once its CRC passes.
    let restart = RestartFields {
        sync: 0x31EC,
        ..RestartFields::default()
    };
    let mut seg = craft::restart(&restart);
    seg.flag(true);
    assert!(matches!(
        craft::decode(&[craft::unit(&seg, true)]),
        Err(pieria_core::Error::Unsupported { .. })
    ));
    let last = seg.0.len() - 2;
    seg.0[last] ^= true;
    // The segment's own CRC is made right by `unit`, so only the restart header's catches it.
    assert!(matches!(
        craft::decode(&[craft::unit(&seg, true)]),
        Err(pieria_core::Error::Invalid { .. })
    ));
}
