use super::*;

/// Packs (value, width) fields most significant bit first, padding the last byte with zeros.
fn pack(fields: &[(u64, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut used = 0u32;
    for &(value, width) in fields {
        for i in (0..width).rev() {
            if used.is_multiple_of(8) {
                out.push(0);
            }
            if let Some(last) = out.last_mut() {
                *last |= u8::from((value >> i) & 1 == 1) << (7 - used % 8);
            }
            used += 1;
        }
    }
    out
}

/// A sequence header for a 1920x1080 picture: the profile, then `points` (the timing and
/// operating points, or the level alone when `reduced`), the coding tools and then `colour`.
fn header(profile: u64, reduced: bool, points: &[(u64, u32)], colour: &[(u64, u32)]) -> Vec<u8> {
    let mut f = vec![(profile, 3), (0, 1), (u64::from(reduced), 1)];
    f.extend_from_slice(points);
    f.extend_from_slice(&[(15, 4), (15, 4), (1919, 16), (1079, 16)]);
    if !reduced {
        f.push((0, 1)); // frame_id_numbers_present_flag
    }
    f.push((0, 3));
    if !reduced {
        // Four compound and motion tools, order hints on with their two tools, screen content
        // tools chosen per frame, integer motion vectors chosen per frame, 7 order hint bits.
        f.extend_from_slice(&[(0, 4), (1, 1), (3, 2), (1, 1), (1, 1), (6, 3)]);
    }
    f.push((0, 3));
    f.extend_from_slice(colour);
    f.extend_from_slice(&[(1, 1), (1, 1)]); // film grain, trailing bit
    pack(&f)
}

/// One operating point at level 8 and the main tier, without timing.
const PLAIN: [(u64, u32); 6] = [(0, 1), (0, 1), (0, 5), (0, 12), (8, 5), (0, 1)];

/// 10-bit 4:2:0 with BT.2020 primaries and matrix, PQ, limited range, colocated chroma.
const HDR10: [(u64, u32); 9] = [
    (1, 1),
    (0, 1),
    (1, 1),
    (9, 8),
    (16, 8),
    (9, 8),
    (0, 1),
    (2, 2),
    (0, 1),
];

#[test]
fn splits_obus_with_and_without_sizes_and_extensions() {
    let data = [
        0x12, 0x00, // temporal delimiter, size 0
        0x0A, 0x02, 0xAA, 0xBB, // sequence header, size 2
        0x36, 0x48, 0x01, 0xCC, // frame with temporal 2 and spatial 1, size 1
        0x30, 0xDD, 0xEE, // frame without a size: the rest
    ];
    let o = obus(&data).unwrap();
    let types: Vec<_> = o.iter().map(|o| o.obu_type).collect();
    assert_eq!(types, [2, 1, 6, 6]);
    assert_eq!(o[1].payload, [0xAA, 0xBB]);
    assert_eq!(
        (o[2].temporal_id, o[2].spatial_id, o[2].payload),
        (2, 1, &[0xCC][..])
    );
    assert_eq!(o[3].payload, [0xDD, 0xEE]);
}

#[test]
fn refuses_broken_obus() {
    assert!(obus(&[0x92, 0x00]).is_err(), "forbidden bit");
    assert!(obus(&[0x0A, 0x03, 0xAA]).is_err(), "size past the end");
    assert!(obus(&[0x0A, 0x80]).is_err(), "size cut short");
    assert!(
        obus(&[0x0A, 0x80, 0x80, 0x80, 0x80, 0x10]).is_err(),
        "over 32 bits"
    );
    assert!(obus(&[0x0E]).is_err(), "extension missing");
    assert_eq!(obus(&[]).unwrap(), []);
}

#[test]
fn reads_leb128() {
    assert_eq!(leb128(&[0x00]), Some((0, &[][..])));
    assert_eq!(leb128(&[0x80, 0x01, 0x07]), Some((128, &[0x07][..])));
    assert_eq!(
        leb128(&[0xFF, 0xFF, 0xFF, 0xFF, 0x0F]),
        Some((u64::from(u32::MAX), &[][..]))
    );
    assert_eq!(leb128(&[0x80; 9]), None, "eight bytes all continuing");
}

#[test]
fn reads_a_full_header() {
    let s = parse_sequence_header(&header(0, false, &PLAIN, &HDR10)).unwrap();
    assert_eq!((s.profile, s.level, s.tier), (0, 8, 0));
    assert_eq!((s.width, s.height, s.bit_depth), (1920, 1080, 10));
    assert_eq!((s.subsampling_x, s.subsampling_y), (true, true));
    assert_eq!(s.chroma_sample_position, 2);
    assert_eq!(
        s.colour,
        Colour {
            primaries: 9,
            transfer: 16,
            matrix: 9,
            full_range: false
        }
    );
    assert_eq!(s.timing, None);
    assert!(s.film_grain && !s.still_picture && !s.reduced_still_picture_header);
}

#[test]
fn steps_over_timing_decoder_models_and_later_operating_points() {
    let points = [
        (1, 1), // timing_info_present_flag
        (1001, 32),
        (60_000, 32),
        (1, 1),     // equal_picture_interval
        (0b011, 3), // uvlc 2
        (1, 1),     // decoder_model_info_present_flag
        (9, 5),     // buffer_delay_length_minus_1: 10-bit delays
        (0, 32),
        (0, 5),
        (0, 5),
        (1, 1), // initial_display_delay_present_flag
        (1, 5), // two operating points
        // The first: level 13 with the high tier, a decoder model and a display delay.
        (0, 12),
        (13, 5),
        (1, 1),
        (1, 1),
        (0, 10),
        (0, 10),
        (0, 1),
        (1, 1),
        (3, 4),
        // The second: level 4, no model, no delay.
        (0, 12),
        (4, 5),
        (0, 1),
        (0, 1),
    ];
    let s = parse_sequence_header(&header(0, false, &points, &HDR10)).unwrap();
    assert_eq!((s.level, s.tier), (13, 1));
    assert_eq!(s.timing, Some((1001, 60_000)));
    assert_eq!((s.width, s.height, s.bit_depth), (1920, 1080, 10));
    assert_eq!(s.colour.transfer, 16, "everything after lines up");
}

#[test]
fn reads_a_reduced_still_picture_header() {
    let colour = [(0, 1), (0, 1), (0, 1), (1, 1), (0, 2), (0, 1)];
    let s = parse_sequence_header(&header(0, true, &[(9, 5)], &colour)).unwrap();
    assert!(s.reduced_still_picture_header);
    assert_eq!((s.level, s.tier, s.bit_depth), (9, 0, 8));
    assert_eq!((s.colour.primaries, s.colour.full_range), (2, true));
}

#[test]
fn works_out_bit_depth_and_subsampling_per_profile() {
    // High: 4:4:4, no monochrome flag.
    let high = [(0, 1), (0, 1), (0, 1), (0, 1)];
    let s = parse_sequence_header(&header(1, false, &PLAIN, &high)).unwrap();
    assert_eq!(
        (s.bit_depth, s.subsampling_x, s.subsampling_y),
        (8, false, false)
    );

    // Professional at 12 bits: 4:2:2 read from the header.
    let pro12 = [
        (1, 1),
        (1, 1),
        (0, 1),
        (0, 1),
        (1, 1),
        (1, 1),
        (0, 1),
        (0, 1),
    ];
    let s = parse_sequence_header(&header(2, false, &PLAIN, &pro12)).unwrap();
    assert_eq!(
        (s.bit_depth, s.subsampling_x, s.subsampling_y),
        (12, true, false)
    );
    assert!(s.colour.full_range);

    // Professional at 10 bits: always 4:2:2.
    let pro10 = [(1, 1), (0, 1), (0, 1), (0, 1), (0, 1), (0, 1)];
    let s = parse_sequence_header(&header(2, false, &PLAIN, &pro10)).unwrap();
    assert_eq!(
        (s.bit_depth, s.subsampling_x, s.subsampling_y),
        (10, true, false)
    );

    // Monochrome: the range, then nothing else.
    let mono = [(0, 1), (1, 1), (0, 1), (1, 1)];
    let s = parse_sequence_header(&header(0, false, &PLAIN, &mono)).unwrap();
    assert!(s.monochrome && s.colour.full_range && s.film_grain);

    // BT.709, sRGB and the identity matrix: 4:4:4 and full range without reading either.
    let srgb = [(0, 1), (1, 1), (1, 8), (13, 8), (0, 8), (0, 1)];
    let s = parse_sequence_header(&header(1, false, &PLAIN, &srgb)).unwrap();
    assert_eq!(
        (s.subsampling_x, s.colour.full_range, s.colour.transfer),
        (false, true, 13)
    );
}

#[test]
fn refuses_reserved_profiles_and_short_headers() {
    assert!(matches!(
        parse_sequence_header(&[0x60]),
        Err(Error::Unsupported { .. })
    ));
    let whole = header(0, false, &PLAIN, &HDR10);
    for n in 0..whole.len() - 1 {
        assert!(parse_sequence_header(&whole[..n]).is_err(), "cut at {n}");
    }
}

#[test]
fn reads_a_configuration_record() {
    // Main, level 8, 10-bit 4:2:0 with colocated chroma, a presentation delay of 4, then a
    // temporal delimiter OBU.
    let c = parse_av1_config(&[0x81, 0x08, 0x4E, 0x13, 0x12, 0x00]).unwrap();
    assert_eq!((c.profile, c.level, c.tier), (0, 8, 0));
    assert!(c.high_bitdepth && !c.twelve_bit && !c.monochrome);
    assert_eq!(
        (c.subsampling_x, c.subsampling_y, c.chroma_sample_position),
        (true, true, 2)
    );
    assert_eq!(c.initial_presentation_delay, Some(4));
    assert_eq!(c.config_obus, [0x12, 0x00]);

    let c = parse_av1_config(&[0x81, 0x2D, 0xF0, 0x00]).unwrap();
    assert_eq!((c.profile, c.level, c.tier), (1, 13, 1));
    assert!(c.twelve_bit && c.monochrome && c.initial_presentation_delay.is_none());
}

#[test]
fn refuses_other_record_versions_and_short_records() {
    assert!(matches!(
        parse_av1_config(&[0x82, 0, 0, 0]),
        Err(Error::Unsupported { .. })
    ));
    assert!(
        parse_av1_config(&[0x0A, 0, 0, 0]).is_err(),
        "an OBU, not a record"
    );
    assert!(parse_av1_config(&[0x81, 0, 0]).is_err());
}
