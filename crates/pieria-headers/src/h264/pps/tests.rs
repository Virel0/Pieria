use super::*;
use crate::h264::build::{PpsSpec, poc_type_0, sps, sps_fields};
use crate::test_bits::{nal, se, ue};

fn frames() -> Sps {
    sps(&sps_fields(66, &[], 0, &poc_type_0(0), None))
}

fn refused(spec: &PpsSpec, sps: &Sps) -> Error {
    parse_picture(&nal(0x68, &spec.fields()), sps, &Limits::default()).unwrap_err()
}

#[test]
fn reads_the_fields_before_the_optional_ones() {
    let spec = PpsSpec {
        cabac: true,
        bottom_field_pic_order: true,
        l0_minus1: 31,
        l1_minus1: 2,
        weighted_pred: true,
        weighted_bipred_idc: 1,
        init_qp_minus26: -26,
        deblocking: true,
        redundant: true,
        ..PpsSpec::default()
    };
    let p = spec.read(&frames());
    assert!(p.entropy_coding_mode && p.bottom_field_pic_order_in_frame_present);
    assert_eq!(
        (
            p.num_ref_idx_l0_default_active_minus1,
            p.num_ref_idx_l1_default_active_minus1
        ),
        (31, 2)
    );
    assert_eq!((p.weighted_bipred_idc, p.pic_init_qp_minus26), (1, -26));
    assert!(p.deblocking_filter_control_present && p.redundant_pic_cnt_present);
    // With nothing more sent, no 8x8 transform or matrix, and Cr's offset is Cb's.
    assert!(!p.transform_8x8_mode && p.scaling.is_none());
    assert_eq!(p.second_chroma_qp_index_offset, p.chroma_qp_index_offset);
    assert_eq!(picture_ids(&nal(0x68, &spec.fields())), Ok((0, 0)));
}

#[test]
fn reads_8x8_transforms_matrices_and_the_second_chroma_offset() {
    // A sequence matrix with list 0 all 20s, so the picture's falls back to it (rule B).
    let mut list = vec![(1, 1), se(12), se(-20)];
    list.extend([(0, 1); 7]);
    let mut high = vec![ue(1), ue(0), ue(0), (0, 1), (1, 1)];
    high.extend(list);
    let s = sps(&sps_fields(100, &high, 0, &poc_type_0(0), None));
    // The picture's: 8x8 transforms, a matrix of eight lists sending only list 3 (all 9s).
    let mut tail = vec![(1, 1), (1, 1), (0, 3), (1, 1), se(1), se(-9)];
    tail.extend([(0, 1); 4]);
    tail.push(se(-5));
    let p = PpsSpec {
        tail,
        ..PpsSpec::default()
    }
    .read(&s);
    assert!(p.transform_8x8_mode);
    assert_eq!(p.second_chroma_qp_index_offset, -5);
    let m = p.scaling.unwrap();
    assert_eq!(m.present, 1 << 3);
    assert_eq!(
        m.lists.list_4x4,
        [[20; 16], [20; 16], [20; 16], [9; 16], [9; 16], [9; 16]]
    );
    assert_eq!(p.scaling_lists(&s), m.lists);
    // Rule A when the sequence sends no matrix: list 0 is the default.
    let mut tail = vec![(0, 1), (1, 1), (0, 6)];
    tail.push(se(0));
    let p = PpsSpec {
        tail,
        ..PpsSpec::default()
    }
    .read(&frames());
    assert_eq!(p.scaling.unwrap().lists.list_4x4[0][0], 6);
    assert_eq!(
        PpsSpec::default().read(&frames()).scaling_lists(&frames()),
        ScalingLists::FLAT
    );
}

#[test]
fn reads_each_kind_of_slice_group_map() {
    let s = frames(); // 12 map units, 4 wide
    let read = |groups: Vec<(u64, u32)>| {
        PpsSpec {
            groups,
            ..PpsSpec::default()
        }
        .read(&s)
        .slice_groups
        .unwrap()
    };
    let g = read(vec![ue(2), ue(0), ue(1), ue(0), ue(5)]);
    assert_eq!(
        (g.num_slice_groups_minus1, g.map),
        (2, SliceGroupMap::Interleaved(vec![1, 0, 5]))
    );
    assert_eq!(read(vec![ue(1), ue(1)]).map, SliceGroupMap::Dispersed);
    let g = read(vec![ue(2), ue(2), ue(0), ue(5), ue(6), ue(11)]);
    assert_eq!(g.map, SliceGroupMap::Foreground(vec![(0, 5), (6, 11)]));
    let g = read(vec![ue(1), ue(4), (1, 1), ue(2)]);
    let changing = SliceGroupMap::Changing {
        map_type: 4,
        change_direction: true,
        change_rate_minus1: 2,
    };
    assert_eq!(g.map, changing);
    // Three groups: two bits an ID.
    let mut explicit = vec![ue(2), ue(6), ue(11)];
    explicit.extend((0..12).map(|i| (i % 3, 2)));
    let ids = (0..12).map(|i| u8::try_from(i % 3).unwrap()).collect();
    assert_eq!(read(explicit).map, SliceGroupMap::Explicit(ids));
}

#[test]
fn refuses_slice_groups_that_dont_fit_the_picture() {
    let s = frames();
    let bad = |groups: Vec<(u64, u32)>| {
        refused(
            &PpsSpec {
                groups,
                ..PpsSpec::default()
            },
            &s,
        )
    };
    assert!(
        matches!(bad(vec![ue(8)]), Error::Invalid { .. }),
        "nine groups"
    );
    assert!(
        matches!(bad(vec![ue(1), ue(7)]), Error::Invalid { .. }),
        "map type 7"
    );
    assert!(
        matches!(
            bad(vec![ue(1), ue(0), ue(0), ue(12)]),
            Error::Invalid { .. }
        ),
        "a run past"
    );
    // Corners: 5 is right of 6 in a picture 4 wide (columns 1 and 2, but 6 is lower).
    assert!(matches!(
        bad(vec![ue(1), ue(2), ue(6), ue(5)]),
        Error::Invalid { .. }
    ));
    assert!(
        matches!(bad(vec![ue(1), ue(2), ue(3), ue(4)]), Error::Invalid { .. }),
        "column 3 to 0"
    );
    assert!(
        matches!(bad(vec![ue(1), ue(6), ue(10)]), Error::Invalid { .. }),
        "11 IDs for 12"
    );
    let mut too_high = vec![ue(2), ue(6), ue(11)];
    too_high.extend([(3, 2); 12]);
    assert!(
        matches!(bad(too_high), Error::Invalid { .. }),
        "an ID past the groups"
    );
    // Many IDs claimed in a short unit: refused before anything is held for them.
    let tight = Limits {
        max_elements: 4,
        ..Limits::default()
    };
    let mut groups = vec![ue(1), ue(6), ue(11)];
    groups.extend([(0, 1); 12]);
    let unit = nal(
        0x68,
        &PpsSpec {
            groups,
            ..PpsSpec::default()
        }
        .fields(),
    );
    assert!(matches!(
        parse_picture(&unit, &s, &tight),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn refuses_other_sequences_and_values_past_their_ranges() {
    let s = frames();
    let mut other = s.clone();
    other.seq_parameter_set_id = 1;
    assert!(matches!(
        refused(&PpsSpec::default(), &other),
        Error::Invalid { .. }
    ));
    let deep = |minus26| PpsSpec {
        init_qp_minus26: minus26,
        ..PpsSpec::default()
    };
    assert!(
        matches!(refused(&deep(-27), &s), Error::Invalid { .. }),
        "QP −1 at 8 bits"
    );
    let ten_bits = sps(&sps_fields(
        110,
        &[ue(1), ue(2), ue(2), (0, 1), (0, 1)],
        0,
        &poc_type_0(0),
        None,
    ));
    assert_eq!(
        deep(-38).read(&ten_bits).pic_init_qp_minus26,
        -38,
        "QP −12 at 10 bits"
    );
    assert!(matches!(
        refused(
            &PpsSpec {
                weighted_bipred_idc: 3,
                ..PpsSpec::default()
            },
            &s
        ),
        Error::Invalid { .. }
    ));
    assert!(matches!(
        refused(
            &PpsSpec {
                l0_minus1: 32,
                ..PpsSpec::default()
            },
            &s
        ),
        Error::Invalid { .. }
    ));
    assert!(
        parse_picture(&[0x67, 0x80], &s, &Limits::default()).is_err(),
        "not a PPS"
    );
    assert!(picture_ids(&[]).is_err());
}
