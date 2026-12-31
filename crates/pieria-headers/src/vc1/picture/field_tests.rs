//! Field picture headers built field by field, as tables 85 to 89 lay them out.

use super::*;
use crate::test_bits::pack;

/// A raw bitplane: `INVERT`, then `IMODE` 0000b.
const RAW: [(u64, u32); 2] = [(0, 1), (0, 4)];

fn total(fields: &[(u64, u32)]) -> u64 {
    fields.iter().map(|&(_, n)| u64::from(n)).sum()
}

fn coding() -> Coding {
    Coding {
        profile: Profile::Advanced,
        size: (64, 80),
        interlace: true,
        pulldown: true,
        refdist: true,
        extended_mv: true,
        extended_dmv: true,
        ..Coding::default()
    }
}

/// The fields two P fields share: bottom field first, `REFDIST` 4.
const FRAME: [(u64, u32); 7] = [
    (3, 2),  // FCM: field interlace
    (3, 3),  // FPTYPE: P/P
    (0, 1),  // TFF
    (1, 1),  // RFF
    (1, 1),  // RNDCTRL
    (0, 1),  // UVSAMP
    (14, 4), // REFDIST: 1110b
];

/// A P field's own header: two references, Mixed-MV with intensity compensation of the
/// bottom reference field.
fn p_field() -> Vec<(u64, u32)> {
    vec![
        (10, 5), // PQINDEX: PQUANT 7
        (1, 1),  // NUMREF
        (2, 2),  // MVRANGE: 10b
        (6, 3),  // DMVRANGE: 110b
        (1, 4),  // MVMODE: intensity compensation
        (1, 2),  // MVMODE2: Mixed-MV
        (1, 2),  // INTCOMPFIELD: 01b
        (33, 6), // LUMSCALE1
        (44, 6), // LUMSHIFT1
        (5, 3),  // MBMODETAB
        (6, 3),  // IMVTAB
        (7, 3),  // ICBPTAB
        (2, 2),  // 4MVBPTAB
        (0, 1),  // TRANSACFRM
        (1, 1),  // TRANSDCTAB
    ]
}

#[test]
fn reads_the_fields_a_pair_shares_and_a_p_field() {
    let c = coding();
    let mut fields = FRAME.to_vec();
    let shared = total(&fields);
    fields.extend(p_field());
    let data = pack(&fields);
    let frame = parse_field_frame(&data, &c).unwrap();
    assert_eq!(frame.kinds, [PictureType::P, PictureType::P]);
    assert!(!frame.tff && frame.rounding);
    assert_eq!((frame.refdist, frame.header_bits), (4, shared));
    let h = parse_field(&data, shared, &c, &frame, false, &Limits::default()).unwrap();
    assert_eq!(
        (h.fcm, h.kind),
        (FrameCoding::FieldInterlace, PictureType::P)
    );
    assert_eq!((h.pquant, h.mvrange, h.dmvrange), (7, 1, 2));
    assert_eq!(
        (h.mv_mode, h.mv_mode2),
        (MvMode::IntensityCompensation, MvMode::Mixed)
    );
    assert_eq!(
        (h.mbmodetab, h.mvtab, h.cbptab, h.four_mv_bp_tab),
        (5, 6, 7, 2)
    );
    assert_eq!(h.header_bits, total(&fields));
    let f = h.field.unwrap();
    assert!(!f.second && f.bottom && f.two_references);
    assert_eq!((f.refdist, f.intensity), (4, [None, Some((33, 44))]));
    // The second field's header stands alone after its start code: the top field here.
    let own = pack(&p_field());
    let h = parse_field(&own, 0, &c, &frame, true, &Limits::default()).unwrap();
    assert_eq!(h.field.map(|f| (f.second, f.bottom)), Some((true, false)));
    assert_eq!(h.header_bits, total(&p_field()));
}

#[test]
fn reads_b_and_bi_fields_with_a_field_s_bitplanes() {
    let c = Coding {
        pulldown: false,
        refdist: false,
        extended_dmv: false,
        extended_mv: false,
        ..coding()
    };
    // 80 lines: a field of 40, three macroblock rows of four.
    assert_eq!((c.macroblocks(), c.field_macroblocks()), ((4, 5), (4, 3)));
    let mut fields = vec![
        (3, 2), // FCM
        (5, 3), // FPTYPE: B/BI
        (0, 1), // RNDCTRL
        (0, 1), // UVSAMP
        (2, 3), // BFRACTION: 2/3
    ];
    let shared = total(&fields);
    fields.extend([
        (20, 5), // PQINDEX: PQUANT 17
        (1, 1),  // MVMODE (table 107): 1-MV half-pel bilinear
        (0, 1),  // FORWARDMB: INVERT
        (2, 2),  // IMODE: Norm-2
    ]);
    // Twelve macroblocks, two at a time: 0b (none), 100b, 101b, 11b (both), 0b, 0b.
    fields.extend([(0, 1), (4, 3), (5, 3), (3, 2), (0, 1), (0, 1)]);
    fields.extend([(1, 3), (2, 3), (3, 3), (1, 1), (0, 1), (0, 1)]);
    let data = pack(&fields);
    let frame = parse_field_frame(&data, &c).unwrap();
    assert_eq!(frame.kinds, [PictureType::B, PictureType::Bi]);
    assert_eq!((frame.bfraction, frame.tff, frame.refdist), (2, true, 0));
    let h = parse_field(&data, shared, &c, &frame, false, &Limits::default()).unwrap();
    assert_eq!(
        (h.kind, h.mv_mode, h.bfraction),
        (PictureType::B, MvMode::HalfPelBilinear, 2)
    );
    assert_eq!(
        h.field.map(|f| (f.two_references, f.bottom)),
        Some((true, false))
    );
    assert_eq!(
        h.planes.forwardmb,
        Some(Plane::Bits(vec![0, 0, 1, 0, 0, 1, 1, 1, 0, 0, 0, 0]))
    );
    assert_eq!((h.mbmodetab, h.mvtab, h.cbptab, h.transacfrm), (1, 2, 3, 1));
    assert_eq!(h.header_bits, total(&fields));
    // The BI field: ACPRED raw, no CONDOVER without OVERLAP.
    let mut own = vec![(3, 5), (1, 1)];
    own.extend(RAW);
    own.extend([(0, 1), (0, 1), (1, 1)]);
    let h = parse_field(&pack(&own), 0, &c, &frame, true, &Limits::default()).unwrap();
    assert_eq!((h.kind, h.pquant, h.halfqp), (PictureType::Bi, 3, true));
    assert_eq!(h.planes.acpred, Some(Plane::Raw));
    assert_eq!(h.header_bits, total(&own));
}

#[test]
fn refuses_what_is_no_pair_of_fields_and_a_distance_too_long() {
    let c = coding();
    // A frame picture.
    assert!(parse_field_frame(&pack(&[(2, 2), (0, 30)]), &c).is_err());
    // Field pictures in a sequence that isn't interlaced.
    let progressive = Coding {
        interlace: false,
        ..c
    };
    assert!(parse_field_frame(&pack(&FRAME), &progressive).is_err());
    // REFDIST 17: 11b, fourteen 1s and a 0.
    let far = [
        (3, 2),
        (0, 3),
        (1, 1),
        (0, 1),
        (0, 1),
        (0, 1),
        (0xFFFF, 16),
        (0, 1),
    ];
    assert!(parse_field_frame(&pack(&far), &c).is_err());
    let near = [
        (3, 2),
        (0, 3),
        (1, 1),
        (0, 1),
        (0, 1),
        (0, 1),
        (0x7FFF, 15),
        (0, 1),
    ];
    assert_eq!(
        parse_field_frame(&pack(&near), &c).map(|f| f.refdist).ok(),
        Some(16)
    );
}

#[test]
fn reads_a_field_slice_and_the_headers_it_repeats() {
    let c = coding();
    // Row 4 is the second field's second row: three rows to a field.
    let mut fields = vec![(4, 9), (1, 1)];
    fields.extend(FRAME);
    fields.extend(p_field());
    let header = total(&fields);
    fields.push((0xA5, 8));
    let s = parse_field_slice(&pack(&fields), &c, 3, &Limits::default()).unwrap();
    assert_eq!((s.address, s.header_bits), (4, header));
    let field = s.picture.and_then(|p| p.field).unwrap();
    assert!(field.second && !field.bottom);
    let bare = |row: u64, after: u16| {
        parse_field_slice(&pack(&[(row, 9), (0, 7)]), &c, after, &Limits::default())
    };
    assert_eq!(
        bare(2, 0).map(|s| (s.address, s.header_bits)).ok(),
        Some((2, 10))
    );
    // Row 0 and row 3 start a field, row 6 is past both, and rows only go down.
    for row in [0, 3, 6] {
        assert!(bare(row, 0).is_err());
    }
    assert!(bare(4, 4).is_err());
}

#[test]
fn a_field_s_bitplanes_stay_within_the_limits() {
    let limits = Limits {
        max_allocation: 10,
        ..Limits::default()
    };
    let c = coding();
    let frame = parse_field_frame(&pack(&FRAME), &c).unwrap();
    let refused = parse_field(&pack(&p_field()), 0, &c, &frame, true, &limits);
    assert!(matches!(refused, Err(Error::TooLarge { .. })));
}
