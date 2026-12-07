use super::*;

/// A code book's codewords, checked to be a complete prefix code: no codeword starts another,
/// and the Kraft sum is exactly 1, so every bit string starts with exactly one codeword.
fn complete_prefix_code(codes: &[(u32, u8)]) {
    let mut kraft = 0u64;
    for (i, &(code, len)) in codes.iter().enumerate() {
        assert!(
            (1..=24).contains(&len) && u64::from(code) >> len == 0,
            "{i}"
        );
        kraft += 1u64 << (32 - len);
        for &(other, other_len) in &codes[i + 1..] {
            let n = len.min(other_len);
            assert_ne!(code >> (len - n), other >> (other_len - n), "{i}");
        }
    }
    assert_eq!(kraft, 1u64 << 32);
}

/// Every tuple of `dim` values from `low` to `high` appears exactly once.
fn every_tuple<const D: usize>(book: &[(u32, u8, [i8; D])], low: i8, high: i8) {
    let span = usize::try_from(high - low + 1).unwrap();
    let mut seen = vec![false; span.pow(D as u32)];
    for &(_, _, values) in book {
        let index = values.iter().fold(0, |acc, &v| {
            assert!((low..=high).contains(&v));
            acc * span + usize::try_from(v - low).unwrap()
        });
        assert!(!seen[index], "{values:?} twice");
        seen[index] = true;
    }
    assert!(seen.iter().all(|&s| s));
}

fn codes<const D: usize>(book: &[(u32, u8, [i8; D])]) -> Vec<(u32, u8)> {
    book.iter().map(|&(c, l, _)| (c, l)).collect()
}

#[test]
fn spectral_books_are_complete_and_cover_their_values() {
    complete_prefix_code(&codes(&BOOK_1));
    complete_prefix_code(&codes(&BOOK_2));
    complete_prefix_code(&codes(&BOOK_3));
    complete_prefix_code(&codes(&BOOK_4));
    complete_prefix_code(&codes(&BOOK_5));
    complete_prefix_code(&codes(&BOOK_6));
    complete_prefix_code(&codes(&BOOK_7));
    complete_prefix_code(&codes(&BOOK_8));
    complete_prefix_code(&codes(&BOOK_9));
    complete_prefix_code(&codes(&BOOK_10));
    complete_prefix_code(&codes(&BOOK_11));
    every_tuple(&BOOK_1, -1, 1);
    every_tuple(&BOOK_2, -1, 1);
    every_tuple(&BOOK_3, 0, 2);
    every_tuple(&BOOK_4, 0, 2);
    every_tuple(&BOOK_5, -4, 4);
    every_tuple(&BOOK_6, -4, 4);
    every_tuple(&BOOK_7, 0, 7);
    every_tuple(&BOOK_8, 0, 7);
    every_tuple(&BOOK_9, 0, 12);
    every_tuple(&BOOK_10, 0, 12);
    every_tuple(&BOOK_11, 0, 16);
}

#[test]
fn scale_factor_book_is_complete() {
    let codes: Vec<(u32, u8)> = SCALE_FACTORS.iter().map(|&(c, l, _)| (c, l)).collect();
    complete_prefix_code(&codes);
    let mut diffs: Vec<i8> = SCALE_FACTORS.iter().map(|&(_, _, d)| d).collect();
    diffs.sort_unstable();
    assert_eq!(diffs, (-60..=60).collect::<Vec<i8>>());
    // The shortest codeword is the difference 0, as the frames that measured the spectral books
    // assumed and the scale factor search then found.
    assert_eq!(SCALE_FACTORS[0], (0, 1, 0));
}

#[test]
fn bands_rise_to_the_frame_in_steps_of_four() {
    for (table, end) in [(&LONG, 1024), (&SHORT, 128)] {
        for (index, bands) in table.iter().enumerate() {
            // 7350 Hz alone: AudioToolbox doesn't decode it, so nothing was measured.
            let Some(bands) = bands else {
                assert_eq!(index, 12);
                continue;
            };
            assert_eq!((bands[0], bands[bands.len() - 1]), (0, end));
            assert!(
                bands
                    .windows(2)
                    .all(|w| w[0] < w[1] && (w[1] - w[0]) % 4 == 0)
            );
        }
    }
    let bands_48k = LONG[3].unwrap();
    assert_eq!((bands_48k.len(), bands_48k[10]), (50, 40));
}

#[test]
fn tns_reaches_no_further_than_the_bands() {
    for index in 0..12 {
        for (limit, bands) in [
            (TNS_LONG[index], LONG[index]),
            (TNS_SHORT[index], SHORT[index]),
        ] {
            let bands = bands.unwrap();
            assert!(limit > 0 && usize::from(limit) < bands.len(), "{index}");
        }
    }
    assert_eq!((TNS_LONG[12], TNS_SHORT[12]), (0, 0));
}

#[test]
fn tns_coefficients_rise_through_zero() {
    for table in [&TNS_3[..], &TNS_4[..]] {
        assert_eq!(table[table.len() / 2], 0.0);
        assert!(table.windows(2).all(|w| w[0] < w[1]));
        assert!(table.iter().all(|k| k.abs() < 1.0));
    }
}

#[test]
fn sbr_envelope_books_are_complete_and_cover_their_steps() {
    for (book, reach) in [
        (&ENVELOPE_1_5_FREQUENCY[..], 60),
        (&ENVELOPE_1_5_TIME[..], 60),
        (&ENVELOPE_3_FREQUENCY[..], 31),
        (&ENVELOPE_3_TIME[..], 31),
        (&BALANCE_1_5_FREQUENCY[..], 24),
        (&BALANCE_1_5_TIME[..], 24),
        (&BALANCE_3_FREQUENCY[..], 12),
        (&BALANCE_3_TIME[..], 12),
    ] {
        let codes: Vec<(u32, u8)> = book.iter().map(|&(c, l, _)| (c, l)).collect();
        complete_prefix_code(&codes);
        let mut values: Vec<i8> = book.iter().map(|&(_, _, v)| v).collect();
        values.sort_unstable();
        assert_eq!(values, (-reach..=reach).collect::<Vec<i8>>());
    }
    // The all-zeros codewords the probes filled bands with: "0" in 3 dB steps and "00" in
    // 1.5 dB steps, each a step of 0.
    for book in [&ENVELOPE_3_FREQUENCY[..], &ENVELOPE_3_TIME[..]] {
        assert!(book.contains(&(0, 1, 0)));
    }
    for book in [&ENVELOPE_1_5_FREQUENCY[..], &ENVELOPE_1_5_TIME[..]] {
        assert!(book.contains(&(0, 2, 0)));
    }
}

#[test]
fn sbr_noise_books_are_complete_with_their_unread_codewords() {
    for (book, unread) in [
        (&NOISE_FREQUENCY[..], &NOISE_FREQUENCY_UNREAD[..]),
        (&NOISE_TIME[..], &NOISE_TIME_UNREAD[..]),
    ] {
        let mut codes: Vec<(u32, u8)> = book.iter().map(|&(c, l, _)| (c, l)).collect();
        codes.extend_from_slice(unread);
        complete_prefix_code(&codes);
        let mut values: Vec<i8> = book.iter().map(|&(_, _, v)| v).collect();
        values.sort_unstable();
        assert_eq!(values, (-30..=30).collect::<Vec<i8>>());
    }
}

#[test]
fn ps_books_are_complete_and_cover_their_steps() {
    for (book, low, high) in [
        (&PS_IID_COARSE_FREQUENCY[..], -14, 14),
        (&PS_IID_COARSE_TIME[..], -14, 14),
        (&PS_IID_FINE_FREQUENCY[..], -30, 30),
        (&PS_IID_FINE_TIME[..], -30, 30),
        (&PS_ICC_FREQUENCY[..], -7, 7),
        (&PS_ICC_TIME[..], -7, 7),
        (&PS_IPD_FREQUENCY[..], 0, 7),
        (&PS_IPD_TIME[..], 0, 7),
        (&PS_OPD_FREQUENCY[..], 0, 7),
        (&PS_OPD_TIME[..], 0, 7),
    ] {
        let codes: Vec<(u32, u8)> = book.iter().map(|&(c, l, _)| (c, l)).collect();
        complete_prefix_code(&codes);
        let mut values: Vec<i8> = book.iter().map(|&(_, _, v)| v).collect();
        values.sort_unstable();
        assert_eq!(values, (low..=high).collect::<Vec<i8>>());
    }
}
