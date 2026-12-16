use pieria_core::Limits;

use super::*;
use crate::test_bits::pack;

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
fn writes_a_configuration_record_around_a_sequence_header() {
    let payload = header(0, false, &PLAIN, &HDR10);
    let mut obu = vec![0x0A, payload.len() as u8];
    obu.extend_from_slice(&payload);
    let record = write_av1_config(&obu).unwrap();
    // Main, level 8, Main tier, 10-bit 4:2:0 with colocated chroma, no presentation delay.
    assert_eq!(record[..4], [0x81, 0x08, 0x4E, 0x00]);
    let c = parse_av1_config(&record).unwrap();
    assert_eq!((c.profile, c.level, c.tier), (0, 8, 0));
    assert!(c.high_bitdepth && !c.twelve_bit && !c.monochrome);
    assert_eq!(c.initial_presentation_delay, None);
    assert_eq!(c.config_obus, obu);
}

#[test]
fn writes_no_record_but_around_one_sized_sequence_header() {
    let payload = header(0, false, &PLAIN, &HDR10);
    let mut obu = vec![0x0A, payload.len() as u8];
    obu.extend_from_slice(&payload);
    let twice = [&obu[..], &obu].concat();
    assert!(write_av1_config(&twice).is_err());
    let with_delimiter = [&[0x12, 0x00][..], &obu].concat();
    assert!(write_av1_config(&with_delimiter).is_err());
    let unsized_obu = [&[0x08][..], &payload].concat();
    assert!(write_av1_config(&unsized_obu).is_err());
    assert!(write_av1_config(&[0x12, 0x00]).is_err());
    assert!(write_av1_config(&[]).is_err());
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

#[test]
fn keeps_where_each_obu_and_payload_starts() {
    let data = [0x12, 0x00, 0x0A, 0x02, 0xAA, 0xBB, 0x36, 0x48, 0x01, 0xCC];
    let o = obus(&data).unwrap();
    let at: Vec<_> = o.iter().map(|o| (o.offset, o.payload_offset)).collect();
    assert_eq!(at, [(0, 2), (2, 4), (6, 9)]);
    assert!(o[2].has_extension && !o[1].has_extension);
}

#[test]
fn splits_temporal_units_at_delimiters() {
    let limits = Limits::default();
    let data = [
        0x0A, 0x01, 0xAA, 0x12, 0x00, 0x32, 0x01, 0xBB, 0x12, 0x00, 0x32, 0x01, 0xCC,
    ];
    let units = temporal_units(&data, &limits).unwrap();
    assert_eq!(units, [&data[..3], &data[3..8], &data[8..]]);
    assert_eq!(temporal_units(&[], &limits).unwrap(), Vec::<&[u8]>::new());
    let tight = Limits {
        max_elements: 2,
        ..limits
    };
    assert!(temporal_units(&data, &tight).is_err(), "five OBUs");
}

#[test]
fn reads_the_length_delimited_format() {
    let limits = Limits::default();
    // Two temporal units: a delimiter and a frame without a size field in one frame unit,
    // then a frame with one.
    let data = [
        6, // temporal_unit_size
        5, // frame_unit_size
        1, 0x10, // obu_length, a temporal delimiter without obu_size
        2, 0x30, 0xAA, // a frame OBU, its payload the rest of its obu_length
        5, 4, 3, 0x32, 0x01, 0xBB, // a temporal unit of one frame unit: a frame with obu_size
    ];
    let units = annex_b(&data, &limits).unwrap();
    assert_eq!(units.len(), 2);
    let types: Vec<_> = units[0].iter().map(|o| o.obu_type).collect();
    assert_eq!(types, [2, 6]);
    assert_eq!((units[0][1].payload, units[0][1].offset), (&[0xAA][..], 5));
    assert_eq!(
        (units[1][0].payload, units[1][0].payload_offset),
        (&[0xBB][..], 12)
    );

    // An obu_size that disagrees with its obu_length, and lengths past their unit.
    assert!(annex_b(&[4, 3, 2, 0x32, 0x02], &limits).is_err());
    assert!(annex_b(&[4, 5, 1, 0x10], &limits).is_err());
    assert!(annex_b(&[9, 1, 1, 0x10], &limits).is_err());
    let tight = Limits {
        max_elements: 1,
        ..limits
    };
    assert!(annex_b(&data, &tight).is_err());
}

#[test]
fn reads_every_field_of_a_sequence_header() {
    let points = [
        (1, 1),
        (1001, 32),
        (60_000, 32),
        (1, 1),
        (0b011, 3),
        (1, 1),
        (9, 5),
        (90, 32),
        (4, 5),
        (6, 5),
        (1, 1),
        (1, 5),
        (0x103, 12),
        (13, 5),
        (1, 1),
        (1, 1),
        (500, 10),
        (300, 10),
        (1, 1),
        (1, 1),
        (3, 4),
        (0x101, 12),
        (4, 5),
        (0, 1),
        (0, 1),
    ];
    let s = parse_sequence(&header(0, false, &points, &HDR10)).unwrap();
    let t = s.timing_info.unwrap();
    assert_eq!((t.num_units_in_display_tick, t.time_scale), (1001, 60_000));
    assert!(t.equal_picture_interval);
    assert_eq!(t.num_ticks_per_picture_minus_1, 2);
    let d = s.decoder_model_info.unwrap();
    assert_eq!(
        (
            d.buffer_delay_length_minus_1,
            d.num_units_in_decoding_tick,
            d.buffer_removal_time_length_minus_1,
            d.frame_presentation_time_length_minus_1
        ),
        (9, 90, 4, 6)
    );
    assert_eq!(s.operating_points.len(), 2);
    let p = s.operating_points[0];
    assert_eq!(
        (p.operating_point_idc, p.seq_level_idx, p.seq_tier),
        (0x103, 13, 1)
    );
    let o = p.operating_parameters_info.unwrap();
    assert_eq!((o.decoder_buffer_delay, o.encoder_buffer_delay), (500, 300));
    assert!(o.low_delay_mode);
    assert_eq!(p.initial_display_delay_minus_1, Some(3));
    assert_eq!(s.operating_points[1].operating_parameters_info, None);
    assert_eq!(
        (s.max_frame_width_minus_1, s.max_frame_height_minus_1),
        (1919, 1079)
    );
    assert!(s.enable_order_hint && s.enable_jnt_comp && s.enable_ref_frame_mvs);
    assert_eq!(s.order_hint_bits(), 7);
    assert_eq!(
        (s.seq_force_screen_content_tools, s.seq_force_integer_mv),
        (SELECT, SELECT)
    );
    assert!(s.film_grain_params_present && !s.frame_presentation_times());
    assert_eq!(s.color_config.bit_depth(), 10);
}

#[test]
fn a_decoder_refuses_sequence_headers_a_probe_reads() {
    // Two operating points with the same layers, as the probe's test above sends.
    let points = [
        (0, 1),
        (0, 1),
        (1, 5),
        (0, 12),
        (8, 5),
        (0, 1),
        (0, 12),
        (4, 5),
    ];
    let twice = header(0, false, &points, &HDR10);
    assert!(parse_sequence_header(&twice).is_ok());
    assert!(parse_sequence(&twice).is_err());
    // A reduced still picture header for a stream of more than one picture.
    let reduced = header(0, true, &[(9, 5)], &HDR10);
    assert!(parse_sequence_header(&reduced).is_ok());
    assert!(parse_sequence(&reduced).is_err());
    // A reserved level.
    let reserved = [(0, 1), (0, 1), (0, 5), (0, 12), (24, 5), (0, 1)];
    assert!(parse_sequence(&header(0, false, &reserved, &HDR10)).is_err());
    // The identity matrix with 4:2:0 chroma.
    let identity = [
        (1, 1),
        (0, 1),
        (1, 1),
        (2, 8),
        (2, 8),
        (0, 8),
        (0, 1),
        (0, 2),
        (0, 1),
    ];
    assert!(parse_sequence(&header(0, false, &PLAIN, &identity)).is_err());
    assert!(parse_sequence(&header(0, false, &PLAIN, &HDR10)).is_ok());
}
