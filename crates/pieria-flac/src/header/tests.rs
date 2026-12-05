use super::*;

/// `fields` followed by their CRC-8, as a whole header.
fn with_crc(fields: &[u8]) -> Vec<u8> {
    let mut h = fields.to_vec();
    h.push(crc8(fields));
    h
}

#[test]
fn rfc_9639s_first_example() {
    // RFC 9639, D.1.4: a fixed block size stream's frame 0, one sample in an 8-bit uncommon
    // block size, 44.1 kHz, independent stereo, 16 bits.
    let h = parse_header(&[0xff, 0xf8, 0x69, 0x18, 0x00, 0x00, 0xbf, 0x03]).unwrap();
    assert_eq!(
        h,
        FrameHeader {
            variable: false,
            block_size: 1,
            sample_rate: Some(44_100),
            stereo: Stereo::Independent(2),
            bits_per_sample: Some(16),
            number: 0,
            len: 7,
        }
    );
}

#[test]
fn a_sample_number_of_51_billion_in_seven_bytes() {
    // RFC 9639, 9.1.5's example of a coded number, in a variable block size stream's header.
    let mut fields = vec![0xff, 0xf9, 0xc9, 0xa8];
    fields.extend([0xfe, 0xaf, 0x9f, 0xb5, 0xa3, 0xb8, 0x80]);
    let h = parse_header(&with_crc(&fields)).unwrap();
    assert!(h.variable);
    assert_eq!(h.number, 51_000_000_000);
    assert_eq!((h.block_size, h.sample_rate), (4096, Some(44_100)));
    assert_eq!(h.stereo, Stereo::MidSide);
    assert_eq!(h.bits_per_sample, Some(16));
    assert_eq!(h.len, 12);
    // A frame number may not take seven bytes.
    fields[1] = 0xf8;
    assert!(matches!(
        parse_header(&with_crc(&fields)),
        Err(Error::Invalid { at: 4, .. })
    ));
}

#[test]
fn block_sizes_and_sample_rates_by_code_and_uncommon() {
    let header = |b2: u8, extra: &[u8]| {
        let mut fields = vec![0xff, 0xf8, b2, 0x08, 0x05];
        fields.extend(extra);
        parse_header(&with_crc(&fields))
    };
    for (code, size) in [
        (1, 192),
        (2, 576),
        (5, 4608),
        (8, 256),
        (12, 4096),
        (15, 32768),
    ] {
        assert_eq!(header(code << 4 | 9, &[]).unwrap().block_size, size);
    }
    assert_eq!(header(0x79, &[0xff, 0xfe]).unwrap().block_size, 65535);
    assert_eq!(header(0x69, &[0x0f]).unwrap().block_size, 16);
    for (code, rate) in [(1, 88_200), (3, 192_000), (4, 8_000), (11, 96_000)] {
        assert_eq!(header(0xc0 | code, &[]).unwrap().sample_rate, Some(rate));
    }
    assert_eq!(header(0xc0, &[]).unwrap().sample_rate, None);
    assert_eq!(header(0xcc, &[50]).unwrap().sample_rate, Some(50_000));
    assert_eq!(
        header(0xcd, &[0xac, 0x44]).unwrap().sample_rate,
        Some(44_100)
    );
    assert_eq!(
        header(0xce, &[0x0f, 0xa0]).unwrap().sample_rate,
        Some(40_000)
    );
    // The uncommon block size comes before the uncommon sample rate.
    let h = header(0x6c, &[99, 12]).unwrap();
    assert_eq!((h.block_size, h.sample_rate), (100, Some(12_000)));
}

#[test]
fn forbidden_and_reserved_codes() {
    let header = |b2: u8, b3: u8, extra: &[u8]| {
        let mut fields = vec![0xff, 0xf8, b2, b3, 0x00];
        fields.extend(extra);
        parse_header(&with_crc(&fields))
    };
    assert!(matches!(
        header(0xcf, 0x08, &[]),
        Err(Error::Invalid { .. })
    ));
    assert!(matches!(
        header(0x7c, 0x08, &[0xff, 0xff]),
        Err(Error::Invalid { .. })
    ));
    for (b2, b3) in [(0x0c, 0x08), (0xcc, 0xb8), (0xcc, 0x06), (0xcc, 0x09)] {
        assert!(
            matches!(header(b2, b3, &[]), Err(Error::Unsupported { .. })),
            "{b2:02x} {b3:02x}"
        );
    }
    let stereo = |code: u8| header(0xc9, code << 4 | 8, &[]).unwrap().stereo;
    assert_eq!(stereo(7), Stereo::Independent(8));
    assert_eq!(stereo(8), Stereo::LeftSide);
    assert_eq!(stereo(9), Stereo::SideRight);
    assert_eq!(stereo(10), Stereo::MidSide);
    let depth = |code: u8| header(0xc9, 0x10 | code << 1, &[]).unwrap().bits_per_sample;
    assert_eq!(
        [0, 1, 2, 4, 5, 6, 7].map(depth),
        [
            None,
            Some(8),
            Some(12),
            Some(16),
            Some(20),
            Some(24),
            Some(32)
        ]
    );
}

#[test]
fn a_bad_crc_sync_or_coded_number_is_invalid_and_a_short_header_truncated() {
    let mut h = vec![0xff, 0xf8, 0x69, 0x18, 0x00, 0x00, 0xbf];
    h[6] ^= 1;
    assert!(matches!(
        parse_header(&h),
        Err(Error::Invalid { at: 6, .. })
    ));
    assert_eq!(
        parse_header(&h[..6]),
        Err(Error::Truncated { at: 6 }),
        "the CRC is missing"
    );
    assert!(matches!(
        parse_header(&[0xff, 0xfa, 0x69, 0x18, 0, 0, 0]),
        Err(Error::Invalid { at: 0, .. })
    ));
    // A continuation byte first, and a two-byte number whose second byte isn't one.
    for number in [[0x80, 0x80], [0xc2, 0x02]] {
        let mut fields = vec![0xff, 0xf8, 0xc9, 0x18];
        fields.extend(number);
        assert!(matches!(
            parse_header(&with_crc(&fields)),
            Err(Error::Invalid { at: 4, .. })
        ));
    }
}
