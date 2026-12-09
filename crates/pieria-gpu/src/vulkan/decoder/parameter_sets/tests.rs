use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::h264::{parse_picture, parse_sequence};
use pieria_headers::nal::annex_b;

use super::*;

/// The first SPS and PPS of a stream `pieria-headers` tests with.
fn sets(name: &str) -> (Sps, Pps) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/h264")
        .join(format!("{name}.h264"));
    let data = std::fs::read(path).unwrap();
    let units = annex_b(&data);
    let limits = Limits::default();
    let sps = units.iter().find(|n| n[0] & 0x1F == 7).unwrap();
    let sps = parse_sequence(sps, &limits).unwrap();
    let pps = units.iter().find(|n| n[0] & 0x1F == 8).unwrap();
    let pps = parse_picture(pps, &sps, &limits).unwrap();
    (sps, pps)
}

#[test]
fn names_levels_as_the_headers_do() {
    assert_eq!(std_level(10), Some(0));
    assert_eq!(std_level(9), Some(1));
    assert_eq!(std_level(11), Some(1));
    assert_eq!(std_level(40), Some(10));
    assert_eq!(std_level(62), Some(18));
    assert_eq!(std_level(63), None);
}

#[test]
fn carries_every_field_a_decoder_reads() {
    let (sps, pps) = sets("high");
    let std = StdSets::new(&[&sps], &[&pps]);
    let s = &std.sps[0];
    assert_eq!(s.profile_idc, 100);
    assert_eq!(s.pic_width_in_mbs_minus1, 3);
    assert_eq!(s.pic_height_in_map_units_minus1, 2);
    assert_eq!(s.flags.frame_mbs_only_flag(), 1);
    assert_eq!(s.flags.direct_8x8_inference_flag(), 1);
    assert_eq!(s.max_num_ref_frames, sps.max_num_ref_frames);
    let p = &std.pps[0];
    assert_eq!(p.flags.entropy_coding_mode_flag(), 1);
    assert_eq!(p.flags.transform_8x8_mode_flag(), 1);
    assert_eq!(p.flags.deblocking_filter_control_present_flag(), 1);
    // The stream's matrices are in its PPS: every list it uses is marked present, holding the
    // values parsing gave it.
    assert_eq!(s.flags.seq_scaling_matrix_present_flag(), 0);
    assert!(s.pScalingLists.is_null());
    let matrix = pps.scaling.unwrap();
    assert_eq!(p.flags.pic_scaling_matrix_present_flag(), 1);
    // SAFETY: the pointer is to lists `std` keeps, which live until the end of the test.
    let lists = unsafe { &*p.pScalingLists };
    assert_eq!(lists.scaling_list_present_mask, 0xFF);
    assert_eq!(lists.use_default_scaling_matrix_mask, 0);
    assert_eq!(lists.ScalingList4x4, matrix.lists.list_4x4);
    assert_eq!(lists.ScalingList8x8, matrix.lists.list_8x8);
}

#[test]
fn points_to_the_order_count_cycle() {
    let (mut sps, _) = sets("baseline");
    sps.pic_order_cnt = PicOrderCntType::Cycle {
        delta_pic_order_always_zero: true,
        offset_for_non_ref_pic: -2,
        offset_for_top_to_bottom_field: 1,
        offset_for_ref_frame: vec![4, 6, 8],
    };
    let std = StdSets::new(&[&sps, &sps], &[]);
    for s in &std.sps {
        assert_eq!(s.pic_order_cnt_type, 1);
        assert_eq!(s.flags.delta_pic_order_always_zero_flag(), 1);
        assert_eq!(s.num_ref_frames_in_pic_order_cnt_cycle, 3);
        assert_eq!(
            (s.offset_for_non_ref_pic, s.offset_for_top_to_bottom_field),
            (-2, 1)
        );
        // SAFETY: the pointer is to three values `std` keeps, alive until the end of the test.
        let cycle = unsafe { std::slice::from_raw_parts(s.pOffsetForRefFrame, 3) };
        assert_eq!(cycle, [4, 6, 8]);
    }
}
