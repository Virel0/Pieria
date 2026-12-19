use super::*;

#[test]
fn splits_units_at_three_and_four_byte_start_codes() {
    let stream = [
        0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 0, 1, 0x65, 4,
    ];
    assert_eq!(
        annex_b(&stream),
        [&[0x67, 1, 2][..], &[0x68, 3], &[0x65, 4]]
    );
    assert!(annex_b(&[1, 2, 3]).is_empty(), "no start code, no units");
    assert!(
        annex_b(&[0, 0, 1, 0, 0, 0]).is_empty(),
        "a unit of only zeros is dropped"
    );
}

#[test]
fn takes_out_emulation_prevention_bytes_and_nothing_else() {
    assert_eq!(
        rbsp(&[0x11, 0, 0, 3, 1, 0, 0, 3, 0, 3]),
        [0x11, 0, 0, 1, 0, 0, 0, 3]
    );
    assert_eq!(
        rbsp(&[0, 3, 0, 0, 2]),
        [0, 3, 0, 0, 2],
        "a 03 after one zero stays"
    );
}

#[test]
fn splits_units_that_follow_their_lengths() {
    let sample = [0, 0, 0, 2, 0x09, 0xF0, 0, 0, 0, 1, 0x65];
    assert_eq!(
        length_prefixed(&sample, 4).unwrap(),
        [&[0x09, 0xF0][..], &[0x65]]
    );
    assert_eq!(
        length_prefixed(&[1, 0x41, 2, 0x41, 0x42], 1).unwrap(),
        [&[0x41][..], &[0x41, 0x42]]
    );
    assert!(length_prefixed(&[], 4).unwrap().is_empty());
}

#[test]
fn refuses_lengths_past_the_end_zero_lengths_and_odd_sizes() {
    assert_eq!(
        length_prefixed(&[0, 0, 0, 5, 1, 2], 4),
        Err(Error::Truncated { at: 0 })
    );
    assert_eq!(
        length_prefixed(&[0, 1, 0x41, 0], 2),
        Err(Error::Truncated { at: 3 }),
        "a length cut short"
    );
    assert!(matches!(
        length_prefixed(&[0, 0, 0x41], 2),
        Err(Error::Invalid { at: 0, .. })
    ));
    assert!(length_prefixed(&[1, 0x41], 0).is_err());
    assert!(length_prefixed(&[1, 0x41], 5).is_err());
}

#[test]
fn emulation_prevention_goes_in_where_rbsp_takes_it_out() {
    let data = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0x00,
    ];
    let escaped = emulation_prevented(&data);
    assert_eq!(
        escaped,
        [0, 0, 3, 0, 0, 3, 0, 1, 0, 0, 4, 0, 0, 3, 3, 0, 0, 3]
    );
    assert_eq!(rbsp(&escaped), data);
    assert_eq!(emulation_prevented(&[1, 2, 3]), [1, 2, 3]);
}

#[test]
fn escaped_lengths_count_emulation_prevention_bytes() {
    // RBSP 00 00 01 00 00 00 stored as 00 00 03 01 00 00 03 00.
    let payload = [0, 0, 3, 1, 0, 0, 3, 0];
    assert_eq!(rbsp(&payload), [0, 0, 1, 0, 0, 0]);
    assert_eq!(escaped_length(&payload, 0), 0);
    assert_eq!(
        escaped_length(&payload, 2),
        3,
        "the 03 after two zeros comes with them"
    );
    assert_eq!(escaped_length(&payload, 3), 4);
    assert_eq!(escaped_length(&payload, 5), 7);
    assert_eq!(escaped_length(&payload, 6), 8);
    assert_eq!(escaped_length(&payload, 9), 8, "past the end");
}

/// [`rbsp`] a byte at a time, as clause 7.3.1 words it: a `03` after two zero bytes goes, and
/// the count of zero bytes starts again after it.
fn rbsp_by_bytes(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut zeros = 0;
    for &byte in payload {
        if zeros >= 2 && byte == 0x03 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

#[test]
fn takes_out_what_a_byte_at_a_time_takes_out() {
    // Every payload of up to 9 bytes drawn from 00, 03 and two others: the pattern at every
    // place, alone, twice running, overlapping, and at both ends.
    let bytes = [0u8, 3, 1, 0x80];
    for len in 0..=9u32 {
        for code in 0..4u32.pow(len) {
            let payload: Vec<u8> = (0..len)
                .map(|i| bytes[(code >> (2 * i)) as usize % 4])
                .collect();
            assert_eq!(rbsp(&payload), rbsp_by_bytes(&payload), "{payload:?}");
        }
    }
    // Long payloads of any bytes with zeros and 03 as common as in no stream, and as rare.
    let mut seed = 0x9E37_79B9u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let mut taken = 0;
    for round in 0..2_000 {
        let len = (next() % 600) as usize;
        let payload: Vec<u8> = (0..len)
            .map(|_| match (round % 3, next() % 8) {
                (0, 0..=3) => 0,
                (0, 4 | 5) => 3,
                (1, 0) => 0,
                _ => next() as u8,
            })
            .collect();
        let out = rbsp(&payload);
        assert_eq!(out, rbsp_by_bytes(&payload), "{payload:?}");
        taken += payload.len() - out.len();
    }
    assert!(taken > 10_000, "{taken}");
}
