use super::*;
use crate::h264::build::{poc_type_0, poc_type_1, sps, sps_fields};
use crate::test_bits::{nal, se, ue};

fn refused(fields: &[(u64, u32)]) -> Error {
    parse_sequence(&nal(0x67, fields), &Limits::default()).unwrap_err()
}

#[test]
fn reads_picture_order_count_type_1_with_its_cycle() {
    let s = sps(&sps_fields(
        77,
        &[],
        2,
        &poc_type_1(true, -3, 7, &[4, -2, 9]),
        Some(false),
    ));
    assert_eq!(
        s.pic_order_cnt,
        PicOrderCntType::Cycle {
            delta_pic_order_always_zero: true,
            offset_for_non_ref_pic: -3,
            offset_for_top_to_bottom_field: 7,
            offset_for_ref_frame: vec![4, -2, 9],
        }
    );
    assert_eq!((s.max_frame_num(), s.max_num_ref_frames), (64, 4));
    assert!(!s.frame_mbs_only && !s.mb_adaptive_frame_field);
    assert_eq!((s.width_in_mbs(), s.frame_height_in_mbs()), (4, 6));
    assert_eq!(
        (s.pic_size_in_map_units(), s.cropped_size()),
        (12, (64, 96))
    );
}

#[test]
fn reads_a_high_profiles_chroma_depth_and_scaling_matrix() {
    // 4:4:4 as separate planes, 12 and 10 bits, lossless allowed, a matrix sending only list
    // 0 as "use the default" among its twelve.
    let mut high = vec![ue(3), (1, 1), ue(4), ue(2), (1, 1), (1, 1), (1, 1), se(-8)];
    high.extend([(0, 1); 11]);
    let s = sps(&sps_fields(244, &high, 0, &poc_type_0(0), None));
    assert_eq!((s.chroma_format_idc, s.chroma_array_type()), (3, 0));
    assert_eq!((s.bit_depth_luma_minus8, s.bit_depth_chroma_minus8), (4, 2));
    assert!(s.separate_colour_plane && s.qpprime_y_zero_transform_bypass);
    let m = s.scaling.unwrap();
    assert_eq!((m.present, m.use_default), (1, 1));
    assert_eq!(s.scaling_lists(), m.lists);
    // Without a matrix, the lists are flat.
    let s = sps(&sps_fields(
        100,
        &[ue(1), ue(0), ue(0), (0, 1), (0, 1)],
        0,
        &poc_type_0(0),
        None,
    ));
    assert_eq!((s.scaling, s.scaling_lists()), (None, ScalingLists::FLAT));
}

#[test]
fn refuses_values_past_their_ranges() {
    let poc = poc_type_0(0);
    let high = |chroma, depth| vec![ue(chroma), ue(depth), ue(0), (0, 1), (0, 1)];
    assert!(matches!(
        refused(&sps_fields(100, &high(4, 0), 0, &poc, None)),
        Error::Invalid { .. }
    ));
    assert!(matches!(
        refused(&sps_fields(100, &high(1, 7), 0, &poc, None)),
        Error::Invalid { .. }
    ));
    assert!(matches!(
        refused(&sps_fields(66, &[], 13, &poc, None)),
        Error::Invalid { .. }
    ));
    assert!(matches!(
        refused(&sps_fields(66, &[], 0, &poc_type_0(13), None)),
        Error::Invalid { .. }
    ));
    assert!(matches!(
        refused(&sps_fields(66, &[], 0, &[ue(3)], None)),
        Error::Invalid { .. }
    ));
    let long_cycle = [ue(1), (0, 1), se(0), se(0), ue(256)];
    assert!(matches!(
        refused(&sps_fields(66, &[], 0, &long_cycle, None)),
        Error::Invalid { .. }
    ));
    let id_32 = [(66, 8), (0, 8), (30, 8), ue(32)];
    assert!(matches!(refused(&id_32), Error::Invalid { .. }));
    // 17 reference frames.
    let mut f = sps_fields(66, &[], 0, &poc, None);
    f[7] = ue(17);
    assert!(matches!(refused(&f), Error::Invalid { .. }));
    // An offset of −2^31, one past the range.
    // se(v) of −2^31 is the unsigned code 2^32: 32 zeros, then 2^32 + 1 in 33 bits.
    let low = [ue(1), (0, 1), (0, 32), ((1 << 32) + 1, 33), se(0), ue(0)];
    assert!(matches!(
        refused(&sps_fields(66, &[], 0, &low, None)),
        Error::Invalid { .. }
    ));
}

#[test]
fn holds_the_cycle_and_the_picture_within_the_limits() {
    let tight = Limits {
        max_elements: 11,
        ..Limits::default()
    };
    let unit = nal(0x67, &sps_fields(66, &[], 0, &poc_type_0(0), None));
    assert!(
        matches!(parse_sequence(&unit, &tight), Err(Error::TooLarge { .. })),
        "12 macroblocks"
    );
    let cycle = poc_type_1(false, 0, 0, &[1; 12]);
    let unit = nal(0x67, &sps_fields(66, &[], 0, &cycle, None));
    let tight = Limits {
        max_elements: 12,
        ..Limits::default()
    };
    assert!(parse_sequence(&unit, &tight).is_ok());
    let cycle = poc_type_1(false, 0, 0, &[1; 13]);
    let unit = nal(0x67, &sps_fields(66, &[], 0, &cycle, None));
    assert!(
        matches!(parse_sequence(&unit, &tight), Err(Error::TooLarge { .. })),
        "13 offsets"
    );
}

#[test]
fn keeps_a_vui_cut_short_after_its_timing() {
    let mut f = sps_fields(66, &[], 0, &poc_type_0(0), None);
    f.pop();
    // VUI: no aspect ratio, overscan, signal type or chroma location; timing 1001/60000; then
    // a NAL HRD flag and nothing more.
    f.extend([
        (1, 1),
        (0, 4),
        (1, 1),
        (1001, 32),
        (60000, 32),
        (1, 1),
        (1, 1),
    ]);
    let s = parse_sequence(&nal(0x67, &f), &Limits::default()).unwrap();
    let v = s.vui.unwrap();
    assert_eq!(
        v.timing
            .map(|t| (t.num_units_in_tick, t.time_scale, t.fixed_frame_rate)),
        Some((1001, 60000, true))
    );
    assert_eq!((v.nal_hrd, v.restriction), (None, None));
}
