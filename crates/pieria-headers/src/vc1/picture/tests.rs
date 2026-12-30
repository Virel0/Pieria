//! Picture headers built field by field, as tables 16 to 26 and 82 to 84 lay them out.

use super::*;
use crate::test_bits::pack;

/// A raw bitplane: `INVERT`, then `IMODE` 0000b.
const RAW: [(u64, u32); 2] = [(0, 1), (0, 4)];

fn read(fields: &[(u64, u32)], c: &Coding) -> PictureHeader {
    parse_picture(&pack(fields), c, &Limits::default()).unwrap()
}

fn total(fields: &[(u64, u32)]) -> u64 {
    fields.iter().map(|&(_, n)| u64::from(n)).sum()
}

fn simple(width: u32, height: u32) -> Coding {
    Coding {
        profile: Profile::Simple,
        size: (width, height),
        ..Coding::default()
    }
}

fn advanced(width: u32, height: u32) -> Coding {
    Coding {
        profile: Profile::Advanced,
        size: (width, height),
        ..Coding::default()
    }
}

#[test]
fn reads_a_simple_profile_i_picture() {
    let fields = [
        (1, 2),  // FRMCNT
        (0, 1),  // PTYPE: I
        (50, 7), // BF
        (10, 5), // PQINDEX: PQUANT 7, non-uniform (table 36)
        (2, 2),  // TRANSACFRM: 10b
        (0, 1),  // TRANSACFRM2: 0b
        (1, 1),  // TRANSDCTAB
    ];
    let mut data = fields.to_vec();
    data.push((0xAB, 8)); // the macroblock layer
    let h = read(&data, &simple(176, 144));
    assert_eq!(h.kind, PictureType::I);
    assert_eq!(
        (h.pqindex, h.pquant, h.uniform, h.halfqp),
        (10, 7, false, false)
    );
    assert_eq!((h.transacfrm, h.transacfrm2, h.transdctab), (1, 0, true));
    assert_eq!(h.header_bits, total(&fields));
    assert!(h.tff);
}

#[test]
fn reads_a_main_profile_p_picture_with_intensity_compensation() {
    let c = Coding {
        profile: Profile::Main,
        frame_interpolation: true,
        range_reduction: true,
        max_b_frames: 1,
        extended_mv: true,
        dquant: 1,
        vstransform: true,
        quantizer: 1,
        ..simple(32, 16)
    };
    let mut fields = vec![
        (0, 1), // INTERPFRM
        (3, 2), // FRMCNT
        (1, 1), // RANGEREDFRM
        (1, 1), // PTYPE: P (table 34)
        (5, 5), // PQINDEX: explicit, PQUANT 5
        (1, 1), // HALFQP
        (1, 1), // PQUANTIZER: uniform
        (2, 2), // MVRANGE: 10b
        (1, 4), // MVMODE: 0001b, intensity compensation
        (1, 2), // MVMODE2: 01b, Mixed-MV at PQUANT 12 or below (table 50)
        (33, 6),
        (7, 6),
    ];
    fields.extend(RAW); // MVTYPEMB
    fields.extend([(0, 1), (2, 2), (3, 2)]); // SKIPMB: Norm-2, the pair 11b
    fields.extend([
        (2, 2), // MVTAB
        (1, 2), // CBPTAB
        (1, 1), // DQUANTFRM
        (1, 2), // DQPROFILE: two edges
        (3, 2), // DQDBEDGE
        (2, 3), // PQDIFF: ALTPQUANT 5 + 2 + 1
        (1, 1), // TTMBF
        (2, 2), // TTFRM
        (0, 1), // TRANSACFRM
        (0, 1), // TRANSDCTAB
    ]);
    let h = read(&fields, &c);
    assert_eq!(h.kind, PictureType::P);
    assert!(h.range_reduced && h.halfqp && h.uniform);
    assert_eq!((h.pquant, h.mvrange), (5, 1));
    assert_eq!(
        (h.mv_mode, h.mv_mode2),
        (MvMode::IntensityCompensation, MvMode::Mixed)
    );
    assert_eq!(h.intensity, Some((33, 7)));
    assert_eq!(h.planes.mvtypemb, Some(Plane::Raw));
    assert_eq!(h.planes.skipmb, Some(Plane::Bits(vec![1, 1])));
    assert_eq!((h.mvtab, h.cbptab, h.ttmbf, h.ttfrm), (2, 1, true, 2));
    let d = h.dquant;
    assert!(d.in_frame);
    assert_eq!((d.profile, d.double_edge, d.alt_pquant), (1, 3, 8));
    assert_eq!(h.header_bits, total(&fields));
}

#[test]
fn reads_main_profile_b_and_bi_pictures() {
    let c = Coding {
        profile: Profile::Main,
        max_b_frames: 2,
        ..simple(32, 32)
    };
    let mut fields = vec![
        (0, 2),    // FRMCNT
        (0, 2),    // PTYPE: B or BI
        (0x73, 7), // BFRACTION: 1110011b, 5/6, row 10
        (20, 5),   // PQINDEX: PQUANT 17
        (1, 1),    // MVMODE: 1-MV
    ];
    fields.extend(RAW); // DIRECTMB
    fields.extend(RAW); // SKIPMB
    fields.extend([(0, 2), (3, 2), (3, 2), (1, 1)]);
    let h = read(&fields, &c);
    assert_eq!((h.kind, h.bfraction, h.pquant), (PictureType::B, 10, 17));
    assert_eq!((h.mv_mode, h.transacfrm, h.cbptab), (MvMode::OneMv, 2, 3));
    assert_eq!(h.planes.directmb, Some(Plane::Raw));
    assert_eq!(h.header_bits, total(&fields));
    // BFRACTION 1111111b makes it BI, with a buffer fullness.
    let fields = [
        (0, 2),
        (0, 2),
        (0x7F, 7),
        (0, 7),
        (3, 5),
        (0, 1),
        (0, 1),
        (0, 1),
        (0, 1),
    ];
    let h = read(&fields, &c);
    assert_eq!((h.kind, h.pquant, h.bfraction), (PictureType::Bi, 3, 22));
    assert_eq!(h.header_bits, total(&fields));
}

#[test]
fn refuses_the_bfraction_codes_reserved_in_each_profile() {
    let main = Coding {
        profile: Profile::Main,
        max_b_frames: 2,
        ..simple(32, 32)
    };
    // FRMCNT, PTYPE B or BI, BFRACTION, then a B picture's fields as above.
    let main_b = |code: u64| {
        let mut fields = vec![(0, 2), (0, 2), (code, 7), (20, 5), (1, 1)];
        fields.extend(RAW);
        fields.extend(RAW);
        fields.extend([(0, 2), (3, 2), (3, 2), (1, 1)]);
        parse_picture(&pack(&fields), &main, &Limits::default())
    };
    assert_eq!(main_b(0x7D).map(|h| h.bfraction).ok(), Some(20));
    assert!(main_b(0x7E).is_err());
    // PTYPE B, RNDCTRL, BFRACTION, PQINDEX, HALFQP, MVMODE, DIRECTMB, SKIPMB, MVTAB, CBPTAB,
    // TRANSACFRM, TRANSDCTAB.
    let advanced_b = |code: u64| {
        let mut fields = vec![(2, 2), (0, 1), (code, 7), (4, 5), (0, 1), (1, 1)];
        fields.extend(RAW);
        fields.extend(RAW);
        fields.extend([(0, 2), (0, 2), (0, 1), (0, 1)]);
        parse_picture(&pack(&fields), &advanced(32, 32), &Limits::default())
    };
    assert_eq!(
        advanced_b(0x7D).map(|h| (h.kind, h.bfraction)).ok(),
        Some((PictureType::B, 20))
    );
    // 1111110b is reserved everywhere; 1111111b, BI in the Main profile, is reserved here.
    assert!(advanced_b(0x7E).is_err());
    assert!(advanced_b(0x7F).is_err());
}

#[test]
fn a_simple_or_main_picture_of_a_byte_or_none_is_skipped() {
    let c = simple(32, 32);
    for data in [&[][..], &[0x55]] {
        let h = parse_picture(data, &c, &Limits::default()).unwrap();
        assert_eq!((h.kind, h.header_bits), (PictureType::Skipped, 0));
    }
}

#[test]
fn reads_an_advanced_i_picture_with_pan_scan_and_overlap_flags() {
    let c = Coding {
        frame_counter: true,
        pulldown: true,
        panscan: true,
        postproc_flag: true,
        overlap: true,
        dquant: 2,
        ..advanced(64, 32)
    };
    let mut fields = vec![
        (6, 3),  // PTYPE: I
        (9, 8),  // TFCNTR
        (1, 2),  // RPTFRM: two windows
        (1, 1),  // PS_PRESENT
        (0, 64), // window 1
        (0, 64), // window 2
        (0, 1),  // RNDCTRL
        (3, 5),  // PQINDEX: PQUANT 3, uniform
        (1, 1),  // HALFQP
        (2, 2),  // POSTPROC
    ];
    fields.extend(RAW); // ACPRED
    fields.push((3, 2)); // CONDOVER: 11b
    fields.extend([(0, 1), (3, 3), (0, 1), (1, 1), (1, 2), (0, 1), (0, 1)]); // OVERFLAGS
    fields.extend([(0, 1), (2, 2), (1, 1), (7, 3), (20, 5)]);
    let h = read(&fields, &c);
    assert_eq!(
        (h.kind, h.pquant, h.postproc, h.condover),
        (PictureType::I, 3, 2, 3)
    );
    assert_eq!(h.planes.acpred, Some(Plane::Raw));
    // Columns of 2: column 1 sent as 01.
    assert_eq!(
        h.planes.overflags,
        Some(Plane::Bits(vec![0, 0, 0, 0, 0, 1, 0, 0]))
    );
    assert_eq!((h.transacfrm, h.transacfrm2, h.transdctab), (0, 1, true));
    assert_eq!((h.dquant.in_frame, h.dquant.alt_pquant), (true, 20));
    assert_eq!(h.header_bits, total(&fields));
}

#[test]
fn reads_an_interlaced_frame_p_picture() {
    let c = Coding {
        interlace: true,
        pulldown: true,
        extended_mv: true,
        extended_dmv: true,
        vstransform: true,
        ..advanced(32, 32)
    };
    let mut fields = vec![
        (2, 2),  // FCM: frame interlace
        (0, 1),  // PTYPE: P
        (0, 1),  // TFF
        (1, 1),  // RFF
        (1, 1),  // RNDCTRL
        (0, 1),  // UVSAMP
        (12, 5), // PQINDEX: PQUANT 9
        (6, 3),  // MVRANGE: 110b
        (0, 1),  // DMVRANGE: 0b
        (1, 1),  // 4MVSWITCH
        (1, 1),  // INTCOMP
        (10, 6),
        (20, 6),
    ];
    fields.extend(RAW); // SKIPMB
    fields.extend([
        (3, 2),
        (2, 2),
        (5, 3),
        (1, 2),
        (2, 2),
        (0, 1),
        (0, 1),
        (1, 1),
    ]);
    let h = read(&fields, &c);
    assert_eq!(
        (h.fcm, h.kind),
        (FrameCoding::FrameInterlace, PictureType::P)
    );
    assert!(!h.tff && h.rounding && h.four_mv_switch);
    assert_eq!((h.pquant, h.mvrange, h.dmvrange), (9, 2, 0));
    assert_eq!(h.intensity, Some((10, 20)));
    assert_eq!((h.mbmodetab, h.mvtab, h.cbptab), (3, 2, 5));
    assert_eq!(
        (h.two_mv_bp_tab, h.four_mv_bp_tab, h.transdctab),
        (1, 2, true)
    );
    assert_eq!(h.header_bits, total(&fields));
}

#[test]
fn reads_an_interlaced_frame_b_picture() {
    let c = Coding {
        interlace: true,
        postproc_flag: true,
        ..advanced(32, 32)
    };
    let mut fields = vec![
        (2, 2), // FCM
        (2, 2), // PTYPE: B
        (0, 1), // RNDCTRL
        (1, 1), // UVSAMP
        (4, 5), // PQINDEX
        (0, 1), // HALFQP
        (1, 2), // POSTPROC
        (2, 3), // BFRACTION: 2/3
        (0, 1), // INTCOMP
    ];
    fields.extend(RAW); // DIRECTMB
    fields.extend(RAW); // SKIPMB
    fields.extend([(1, 2), (1, 2), (1, 3), (1, 2), (3, 2), (2, 2), (0, 1)]);
    let h = read(&fields, &c);
    assert_eq!((h.kind, h.bfraction, h.postproc), (PictureType::B, 2, 1));
    assert_eq!((h.four_mv_bp_tab, h.transacfrm, h.intensity), (3, 1, None));
    assert_eq!(h.header_bits, total(&fields));
}

#[test]
fn a_skipped_advanced_picture_ends_after_its_display_fields() {
    let c = Coding {
        interlace: true,
        pulldown: true,
        ..advanced(32, 32)
    };
    // FCM 10b, PTYPE 1111b, TFF, RFF.
    let fields = [(2, 2), (15, 4), (1, 1), (0, 1)];
    let h = read(&fields, &c);
    assert_eq!(
        (h.kind, h.header_bits, h.tff),
        (PictureType::Skipped, 8, true)
    );
}

#[test]
fn refuses_field_pictures_and_reserved_values() {
    let c = Coding {
        interlace: true,
        ..advanced(32, 32)
    };
    let field = parse_picture(&pack(&[(3, 2), (0, 30)]), &c, &Limits::default());
    assert!(matches!(field, Err(Error::Unsupported { .. })));
    // PQINDEX 0.
    let zero = parse_picture(
        &pack(&[(0, 2), (0, 1), (0, 2), (0, 5), (0, 20)]),
        &c,
        &Limits::default(),
    );
    assert!(zero.is_err());
    // A header past its data.
    assert!(matches!(
        parse_picture(&[0xC1], &advanced(32, 32), &Limits::default()),
        Err(Error::Truncated { .. })
    ));
}

#[test]
fn reads_a_slice_header_and_the_picture_header_it_repeats() {
    let c = advanced(32, 48);
    let mut fields = vec![(2, 9), (1, 1), (6, 3), (0, 1), (9, 5)];
    fields.extend(RAW);
    fields.extend([(0, 1), (0, 1), (0, 1)]);
    let header = total(&fields);
    fields.push((0x5A, 8));
    let s = parse_slice(&pack(&fields), &c, 0, &Limits::default()).unwrap();
    assert_eq!(s.address, 2);
    assert_eq!(
        s.picture.map(|p| (p.kind, p.pquant)),
        Some((PictureType::I, 6))
    );
    assert_eq!(s.header_bits, header);
    let bare = parse_slice(&pack(&[(1, 9), (0, 1), (0, 6)]), &c, 0, &Limits::default()).unwrap();
    assert_eq!(
        (bare.address, bare.picture, bare.header_bits),
        (1, None, 10)
    );
    // Row 0 is reserved, and row 3 is past a picture of three rows.
    for row in [0, 3] {
        assert!(parse_slice(&pack(&[(row, 9), (0, 7)]), &c, 0, &Limits::default()).is_err());
    }
}

#[test]
fn refuses_a_slice_not_below_the_one_before() {
    let c = advanced(32, 48);
    let slice = |row: u64, after: u16| {
        parse_slice(&pack(&[(row, 9), (0, 7)]), &c, after, &Limits::default())
    };
    assert_eq!(slice(2, 1).map(|s| s.address).ok(), Some(2));
    // The same row again, or one above, can't start a slice of its own (clause 7.1.2).
    assert!(slice(2, 2).is_err());
    assert!(slice(1, 2).is_err());
}

#[test]
fn bitplanes_stay_within_the_limits() {
    let limits = Limits {
        max_allocation: 100,
        ..Limits::default()
    };
    let data = pack(&[(0, 2), (0, 1), (0, 7), (1, 5), (0, 3)]);
    assert!(parse_picture(&data, &simple(176, 144), &limits).is_ok());
    assert!(parse_picture(&data, &simple(352, 288), &limits).is_err());
}

#[test]
fn tells_the_pictures_shown_before_the_anchor_decoded_before_them() {
    let early = |fields: &[(u64, u32)], c: &Coding| is_shown_early(&pack(fields), c).unwrap();
    // The Advanced profile's types, P to a skipped picture, after `FCM` in an interlaced stream.
    let types = [(0, 1), (2, 2), (6, 3), (14, 4), (15, 4)];
    let expected = [false, true, false, true, false];
    let interlaced = Coding {
        interlace: true,
        ..advanced(64, 48)
    };
    for (kind, expected) in types.into_iter().zip(expected) {
        assert_eq!(early(&[kind, (0, 8)], &advanced(64, 48)), expected);
        assert_eq!(early(&[(2, 2), kind, (0, 8)], &interlaced), expected);
        assert_eq!(early(&[(0, 1), kind, (0, 8)], &interlaced), expected);
    }
    // A pair of fields: `FPTYPE`.
    for pair in 0..8 {
        assert_eq!(early(&[(3, 2), (pair, 3), (0, 8)], &interlaced), pair > 3);
    }
    // Main: 1b P, 01b I, 00b B, after `FRMCNT`; without B-pictures one bit, and a skipped picture.
    let main = Coding {
        profile: Profile::Main,
        max_b_frames: 1,
        ..simple(64, 48)
    };
    for (kind, expected) in [((1, 1), false), ((1, 2), false), ((0, 2), true)] {
        assert_eq!(early(&[(1, 2), kind, (0, 16)], &main), expected);
    }
    assert!(!early(&[(1, 2), (0, 16)], &simple(64, 48)));
    assert!(!is_shown_early(&[], &main).unwrap());
}
