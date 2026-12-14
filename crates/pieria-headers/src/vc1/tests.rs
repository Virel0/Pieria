//! Headers built field by field, as SMPTE ST 421:2013's tables lay them out.

use super::*;
use crate::test_bits::pack;

/// A unit as annex E.3 builds one: the start code, then `fields` with a stop bit and stuffing,
/// emulation prevented.
fn unit(suffix: u8, fields: &[(u64, u32)]) -> Vec<u8> {
    let mut all = fields.to_vec();
    all.push((1, 1));
    let mut out = vec![0, 0, 1, suffix];
    out.extend(nal::emulation_prevented(&pack(&all)));
    out
}

/// A sequence header's fields up to `DISPLAY_EXT`: Advanced, `level`, 4:2:0, the largest coded
/// size, and the interlace and PSF flags.
fn sequence_start(level: u64, size: (u64, u64), interlace: bool, psf: bool) -> Vec<(u64, u32)> {
    vec![
        (3, 2),     // PROFILE
        (level, 3), // LEVEL
        (1, 2),     // COLORDIFF_FORMAT
        (7, 3),     // FRMRTQ_POSTPROC
        (31, 5),    // BITRTQ_POSTPROC
        (0, 1),     // POSTPROCFLAG
        ((size.0 - 2) / 2, 12),
        ((size.1 - 2) / 2, 12),
        (1, 1), // PULLDOWN
        (u64::from(interlace), 1),
        (0, 1), // TFCNTRFLAG
        (0, 1), // FINTERPFLAG
        (1, 1), // RESERVED
        (u64::from(psf), 1),
    ]
}

/// A 1080p sequence header with every part of the display extension and one leaky bucket.
fn full_sequence() -> Vec<(u64, u32)> {
    let mut f = sequence_start(3, (1920, 1088), false, false);
    f.extend([
        (1, 1),     // DISPLAY_EXT
        (1919, 14), // DISP_HORIZ_SIZE
        (1079, 14), // DISP_VERT_SIZE
        (1, 1),     // ASPECT_RATIO_FLAG
        (1, 4),     // ASPECT_RATIO: square
        (1, 1),     // FRAMERATE_FLAG
        (0, 1),     // FRAMERATEIND
        (1, 8),     // FRAMERATENR: 24000
        (2, 4),     // FRAMERATEDR: 1001
        (1, 1),     // COLOR_FORMAT_FLAG
        (5, 8),     // COLOR_PRIM: BT.1700 625 PAL
        (4, 8),     // TRANSFER_CHAR: a gamma of 2.2
        (6, 8),     // MATRIX_COEF: BT.601
        (1, 1),     // HRD_PARAM_FLAG
        (1, 5),     // HRD_NUM_LEAKY_BUCKETS
        (4, 4),
        (4, 4),
        (5000, 16),
        (6000, 16),
    ]);
    f
}

/// An entry point after [`full_sequence`]: closed, with a coded size of 1440x1080, extended
/// motion vectors and luma range mapping.
fn full_entry_point() -> Vec<(u64, u32)> {
    vec![
        (0, 1), // BROKEN_LINK
        (1, 1), // CLOSED_ENTRY
        (0, 1), // PANSCAN_FLAG
        (1, 1), // REFDIST_FLAG
        (1, 1), // LOOPFILTER
        (0, 1), // FASTUVMC
        (1, 1), // EXTENDED_MV
        (1, 2), // DQUANT
        (1, 1), // VSTRANSFORM
        (1, 1), // OVERLAP
        (2, 2), // QUANTIZER
        (200, 8),
        (1, 1), // CODED_SIZE_FLAG
        (719, 12),
        (539, 12),
        (1, 1), // EXTENDED_DMV
        (1, 1), // RANGE_MAPY_FLAG
        (3, 3),
        (0, 1), // RANGE_MAPUV_FLAG
    ]
}

/// A frame unit whose picture header starts with an I-picture's `PTYPE`, 110.
fn frame() -> Vec<u8> {
    unit(FRAME, &[(0b110, 3), (0x1234, 16)])
}

#[test]
fn reads_an_advanced_sequence_and_its_entry_point() {
    let data = [
        unit(SEQUENCE_HEADER, &full_sequence()),
        unit(ENTRY_POINT, &full_entry_point()),
        frame(),
    ]
    .concat();
    let s = find_stream(&data).unwrap().unwrap();
    let q = s.sequence;
    assert_eq!(q.level, 3);
    assert_eq!((q.postproc, q.postproc_flag), ((7, 31), false));
    assert_eq!((q.max_coded_width, q.max_coded_height), (1920, 1088));
    assert_eq!((q.pulldown, q.interlace, q.psf), (true, false, false));
    assert_eq!((q.frame_counter, q.frame_interpolation), (false, false));
    assert_eq!(q.display_size, Some((1920, 1080)));
    assert_eq!(
        (q.aspect_ratio, q.sample_aspect_ratio),
        (Some(1), Some((1, 1)))
    );
    assert_eq!(q.frame_rate, Some((24_000, 1001)));
    assert_eq!(q.colour, Some((5, 4, 6)));
    assert_eq!(q.hrd_buckets, Some(1));
    let e = s.entry_point.unwrap();
    assert_eq!(
        (e.broken_link, e.closed_entry, e.panscan),
        (false, true, false)
    );
    assert_eq!(
        (e.refdist, e.loop_filter, e.fast_uv_mc),
        (true, true, false)
    );
    assert_eq!((e.extended_mv, e.dquant, e.vstransform), (true, 1, true));
    assert_eq!((e.overlap, e.quantizer), (true, 2));
    assert_eq!(e.coded_size, Some((1440, 1080)));
    assert_eq!(
        (e.extended_dmv, e.range_map_y, e.range_map_uv),
        (true, Some(3), None)
    );
    assert!(starts_keyframe(&data));
    assert!(!starts_keyframe(&frame()));
}

#[test]
fn reads_explicit_aspect_ratios_and_frame_rates_and_leaves_reserved_codes_unknown() {
    let display = |aspect: &[(u64, u32)], rate: &[(u64, u32)]| {
        let mut f = sequence_start(1, (720, 480), true, false);
        f.extend([(1, 1), (719, 14), (479, 14), (1, 1)]);
        f.extend_from_slice(aspect);
        f.push((1, 1));
        f.extend_from_slice(rate);
        f.extend([(0, 1), (0, 1)]); // no colour, no HRD
        parse_sequence_header(&pack(&f)).unwrap()
    };
    // 4:3 written out; 29.97 frames a second as FRAMERATEEXP, (958 + 1) / 32.
    let s = display(&[(15, 4), (3, 8), (2, 8)], &[(1, 1), (958, 16)]);
    assert_eq!(
        (s.aspect_ratio, s.sample_aspect_ratio),
        (Some(15), Some((4, 3)))
    );
    assert_eq!(s.frame_rate, Some((959, 32)));
    assert!(s.interlace);
    // Table 7's 10:11 and 160:99; 25 and 30000/1001 frames a second.
    let s = display(&[(3, 4)], &[(0, 1), (2, 8), (1, 4)]);
    assert_eq!(
        (s.sample_aspect_ratio, s.frame_rate),
        (Some((10, 11)), Some((25_000, 1000)))
    );
    let s = display(&[(13, 4)], &[(0, 1), (3, 8), (2, 4)]);
    assert_eq!(
        (s.sample_aspect_ratio, s.frame_rate),
        (Some((160, 99)), Some((30_000, 1001)))
    );
    // Unspecified and reserved aspect codes; a reserved numerator, a forbidden denominator.
    let s = display(&[(0, 4)], &[(0, 1), (8, 8), (1, 4)]);
    assert_eq!((s.sample_aspect_ratio, s.frame_rate), (None, None));
    let s = display(&[(14, 4)], &[(0, 1), (1, 8), (0, 4)]);
    assert_eq!(
        (s.aspect_ratio, s.sample_aspect_ratio, s.frame_rate),
        (Some(14), None, None)
    );
}

#[test]
fn reads_a_sequence_without_extensions_or_an_entry_point() {
    let mut f = sequence_start(0, (176, 144), true, true);
    f.extend([(0, 1), (0, 1)]);
    let s = find_stream(&unit(SEQUENCE_HEADER, &f)).unwrap().unwrap();
    let q = s.sequence;
    assert_eq!((q.max_coded_width, q.max_coded_height), (176, 144));
    assert_eq!((q.interlace, q.psf), (true, true));
    assert_eq!(
        (q.display_size, q.aspect_ratio, q.frame_rate, q.colour),
        (None, None, None, None)
    );
    assert_eq!((q.hrd_buckets, s.entry_point), (None, None));
    // An entry point without a coded size or range mapping, after user data.
    let entry = [
        vec![(1, 1), (0, 1)],
        vec![(0, 1); 5],
        vec![(0, 2), (0, 1), (0, 1), (0, 2)],
    ]
    .concat();
    let mut entry = entry;
    entry.extend([(0, 1), (0, 1), (0, 1)]);
    let data = [
        unit(SEQUENCE_HEADER, &f),
        unit(0x1F, &[(0x1234_5678, 32), (0x80, 8)]),
        unit(ENTRY_POINT, &entry),
        frame(),
    ]
    .concat();
    let e = find_stream(&data).unwrap().unwrap().entry_point.unwrap();
    assert!(e.broken_link && !e.closed_entry);
    assert_eq!(
        (e.coded_size, e.range_map_y, e.range_map_uv),
        (None, None, None)
    );
    // Of two entry points in a row, the second is in effect; one after the first frame isn't.
    let mut sized = entry.clone();
    sized[11] = (1, 1);
    sized.splice(12..12, [(87, 12), (71, 12)]);
    let data = [
        unit(SEQUENCE_HEADER, &f),
        unit(ENTRY_POINT, &entry),
        unit(ENTRY_POINT, &sized),
        frame(),
        unit(ENTRY_POINT, &entry),
    ]
    .concat();
    let e = find_stream(&data).unwrap().unwrap().entry_point.unwrap();
    assert_eq!(e.coded_size, Some((176, 144)));
    let data = [
        unit(SEQUENCE_HEADER, &f),
        frame(),
        unit(ENTRY_POINT, &entry),
    ]
    .concat();
    assert_eq!(find_stream(&data).unwrap().unwrap().entry_point, None);
    // An entry point after a second sequence header isn't the first one's.
    let data = [
        unit(SEQUENCE_HEADER, &f),
        unit(SEQUENCE_HEADER, &f),
        unit(ENTRY_POINT, &entry),
    ]
    .concat();
    assert_eq!(find_stream(&data).unwrap().unwrap().entry_point, None);
}

#[test]
fn takes_out_emulation_prevention() {
    // A 2x2 sequence with no post-processing hints: three zero bytes in a row, escaped.
    let mut f = sequence_start(0, (2, 2), false, false);
    f[3] = (0, 3);
    f[4] = (0, 5);
    f.extend([(0, 1), (0, 1)]);
    let escaped = unit(SEQUENCE_HEADER, &f);
    assert!(
        escaped.len() > pack(&f).len() + 4,
        "no emulation prevention byte went in"
    );
    let s = find_stream(&escaped).unwrap().unwrap().sequence;
    assert_eq!(
        (s.max_coded_width, s.max_coded_height, s.postproc),
        (2, 2, (0, 0))
    );
}

#[test]
fn refuses_malformed_and_cut_headers() {
    let header = |change: fn(&mut Vec<(u64, u32)>)| {
        let mut f = full_sequence();
        change(&mut f);
        parse_sequence_header(&pack(&f))
    };
    assert!(header(|f| f[0] = (2, 2)).is_err(), "a reserved profile");
    assert!(header(|f| f[2] = (2, 2)).is_err(), "4:2:2 sampling");
    assert!(
        header(|f| f[12] = (0, 1)).is_err(),
        "the reserved bit clear"
    );
    // Cut anywhere before its last bit, it's refused.
    let whole = pack(&full_sequence());
    for len in 0..whole.len() {
        assert!(
            parse_sequence_header(&whole[..len]).is_err(),
            "cut at {len}"
        );
    }
    let seq = parse_sequence_header(&whole).unwrap();
    let entry = pack(&full_entry_point());
    for len in 0..entry.len() {
        assert!(
            parse_entry_point(&entry[..len], &seq).is_err(),
            "cut at {len}"
        );
    }
    // A coded size past the sequence's largest.
    let mut e = full_entry_point();
    e[13] = (959, 12);
    e[14] = (544, 12);
    assert!(parse_entry_point(&pack(&e), &seq).is_err());
    // find_stream keeps a good sequence header whose entry point doesn't read, refuses a bad
    // sequence header, and finds none in data without one.
    let bad = [
        unit(SEQUENCE_HEADER, &full_sequence()),
        unit(ENTRY_POINT, &e),
    ]
    .concat();
    let kept = find_stream(&bad).unwrap().unwrap();
    assert_eq!((kept.sequence, kept.entry_point), (seq, None));
    let mut broken = full_sequence();
    broken[0] = (2, 2);
    assert!(find_stream(&unit(SEQUENCE_HEADER, &broken)).is_err());
    assert_eq!(find_stream(&frame()).unwrap(), None);
    assert_eq!(find_stream(&[]).unwrap(), None);
}

/// `STRUCT_C`'s fields in table 263's order, reserved bits as annex J.2 sets them.
fn struct_c(profile: u64, max_b_frames: u64) -> Vec<u8> {
    pack(&[
        (profile, 4),
        (2, 3),  // FRMRTQ_POSTPROC
        (12, 5), // BITRTQ_POSTPROC
        (1, 1),  // LOOPFILTER
        (0, 1),
        (0, 1), // MULTIRES
        (1, 1),
        (1, 1), // FASTUVMC
        (0, 1), // EXTENDED_MV
        (2, 2), // DQUANT
        (1, 1), // VSTRANSFORM
        (0, 1),
        (1, 1), // OVERLAP
        (0, 1), // SYNCMARKER
        (1, 1), // RANGERED
        (max_b_frames, 3),
        (3, 2), // QUANTIZER
        (0, 1), // FINTERPFLAG
        (1, 1),
    ])
}

#[test]
fn reads_simple_and_main_struct_c() {
    let StructC::SimpleMain(m) = parse_struct_c(&struct_c(4, 2)).unwrap() else {
        panic!("not Simple or Main");
    };
    assert_eq!((m.profile, m.postproc), (Profile::Main, (2, 12)));
    assert_eq!(
        (m.loop_filter, m.multires, m.fast_uv_mc),
        (true, false, true)
    );
    assert_eq!((m.extended_mv, m.dquant, m.vstransform), (false, 2, true));
    assert_eq!(
        (m.overlap, m.sync_marker, m.range_reduction),
        (true, false, true)
    );
    assert_eq!(
        (m.max_b_frames, m.quantizer, m.frame_interpolation),
        (2, 3, false)
    );
    let c = parse_struct_c(&struct_c(0, 0)).unwrap();
    assert_eq!(c.profile(), Profile::Simple);
    assert_eq!(parse_struct_c(&struct_c(12, 0)).unwrap(), StructC::Advanced);
    assert_eq!(StructC::Advanced.profile().number(), 3);
    // Annex J.1.1 reserves the other codes; three bytes are too few.
    assert!(parse_struct_c(&struct_c(8, 0)).is_err());
    assert!(parse_struct_c(&struct_c(4, 0)[..3]).is_err());
}

/// Annex L's sequence layer: 0xC5 and `frames`, 4, `STRUCT_C`, the size, 12 and `STRUCT_B`.
fn sequence_layer(frames: u32, c: &[u8], size: (u32, u32), rate: u32) -> Vec<u8> {
    let mut out = (0xC500_0000 | frames).to_le_bytes().to_vec();
    out.extend(4u32.to_le_bytes());
    out.extend_from_slice(c);
    out.extend(size.1.to_le_bytes());
    out.extend(size.0.to_le_bytes());
    out.extend(12u32.to_le_bytes());
    // Level 4 (High), CBR, a 1000 ms buffer; 2 Mbit/s.
    out.extend((4u32 << 29 | 1 << 28 | 1000).to_le_bytes());
    out.extend(2_000_000u32.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out
}

#[test]
fn reads_the_serialized_sequence_layer() {
    let l = parse_sequence_layer(&sequence_layer(10, &struct_c(4, 0), (320, 240), 30)).unwrap();
    assert_eq!(
        (l.frames, l.width, l.height, l.level),
        (Some(10), 320, 240, 4)
    );
    assert_eq!(
        (l.cbr, l.hrd, l.frame_rate),
        (true, Some((1000, 2_000_000)), Some(30))
    );
    assert_eq!(l.struct_c.profile(), Profile::Main);
    // An endless stream at an unknown rate; the Advanced profile with STRUCT_A left zero.
    let l = parse_sequence_layer(&sequence_layer(
        0xFF_FFFF,
        &struct_c(12, 0),
        (0, 0),
        u32::MAX,
    ))
    .unwrap();
    assert_eq!((l.frames, l.frame_rate, l.hrd), (None, None, None));
    assert_eq!((l.struct_c, l.width), (StructC::Advanced, 0));
    // Refused: no 0xC5, a Simple size of 0 or past 8192, cut short.
    let mut bad = sequence_layer(10, &struct_c(0, 0), (320, 240), 30);
    bad[3] = 0xC4;
    assert!(parse_sequence_layer(&bad).is_err());
    assert!(parse_sequence_layer(&sequence_layer(1, &struct_c(0, 0), (0, 240), 30)).is_err());
    assert!(parse_sequence_layer(&sequence_layer(1, &struct_c(0, 0), (8194, 240), 30)).is_err());
    let good = sequence_layer(10, &struct_c(0, 0), (320, 240), 30);
    assert!(parse_sequence_layer(&good[..35]).is_err());
}

#[test]
fn numbers_and_names_profiles() {
    let all = [Profile::Simple, Profile::Main, Profile::Advanced];
    assert_eq!(all.map(Profile::number), [0, 1, 3]);
    assert_eq!(all.map(Profile::name), ["Simple", "Main", "Advanced"]);
}
