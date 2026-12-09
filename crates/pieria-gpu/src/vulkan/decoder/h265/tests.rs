use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::hevc::{parse_picture, parse_sequence, parse_video};
use pieria_headers::nal::annex_b;

use super::*;

/// The first VPS, SPS and PPS of a stream `pieria-headers` tests with.
fn sets(name: &str) -> (Vps, Sps, Pps) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/hevc")
        .join(format!("{name}.h265"));
    let data = std::fs::read(path).unwrap();
    let units = annex_b(&data);
    let limits = Limits::default();
    let find = |t: u8| *units.iter().find(|n| (n[0] >> 1) & 0x3F == t).unwrap();
    let vps = parse_video(find(32), &limits).unwrap();
    let sps = parse_sequence(find(33), &limits).unwrap();
    let pps = parse_picture(find(34), &sps).unwrap();
    (vps, sps, pps)
}

#[test]
fn names_levels_as_the_headers_do() {
    assert_eq!(std_level(30), Some(0));
    assert_eq!(std_level(63), Some(2));
    assert_eq!(std_level(93), Some(4));
    assert_eq!(std_level(120), Some(5));
    assert_eq!(std_level(153), Some(8));
    assert_eq!(std_level(186), Some(12));
    // A number between two levels is held to the next above; none is past 6.2.
    assert_eq!(std_level(61), Some(2));
    assert_eq!(std_level(187), None);
}

#[test]
fn carries_every_field_a_decoder_reads() {
    let (vps, sps, pps) = sets("slices");
    let std = StdSets::new(&[&vps], &[&sps], &[(&pps, &sps)], 1);
    let s = &std.sps[0];
    assert_eq!(
        (s.pic_width_in_luma_samples, s.pic_height_in_luma_samples),
        (64, 64)
    );
    assert_eq!(s.log2_diff_max_min_luma_coding_block_size, 1);
    assert_eq!(
        usize::from(s.num_short_term_ref_pic_sets),
        sps.short_term_ref_pic_sets.len()
    );
    assert_eq!(s.flags.sample_adaptive_offset_enabled_flag(), 1);
    assert_eq!(s.flags.vui_parameters_present_flag(), 0);
    // SAFETY: each pointer is to a value `std` keeps, alive until the end of the test.
    let (ptl, buffering) = unsafe { (&*s.pProfileTierLevel, &*s.pDecPicBufMgr) };
    assert_eq!(ptl.general_profile_idc, 1);
    let highest = sps.highest_ordering();
    let top = usize::from(sps.sps_max_sub_layers_minus1);
    assert_eq!(
        buffering.max_dec_pic_buffering_minus1[top],
        highest.max_dec_pic_buffering_minus1
    );
    let p = &std.pps[0];
    assert_eq!(p.flags.entropy_coding_sync_enabled_flag(), 1);
    assert_eq!(p.flags.sign_data_hiding_enabled_flag(), 1);
    assert_eq!(p.flags.transform_skip_enabled_flag(), 1);
    assert_eq!(p.flags.dependent_slice_segments_enabled_flag(), 0);
    assert_eq!(
        p.pps_beta_offset_div2,
        pps.deblocking.unwrap().pps_beta_offset_div2
    );
    let v = &std.vps[0];
    assert!(!v.pProfileTierLevel.is_null() && !v.pDecPicBufMgr.is_null());
    assert!(v.pHrdParameters.is_null());
}

#[test]
fn gives_every_scaling_list_in_full() {
    // main10 enables the default lists without sending any; scaling sends its own in the SPS.
    let (_, sps, pps) = sets("main10");
    let std = StdSets::new(&[], &[&sps], &[(&pps, &sps)], 2);
    let s = &std.sps[0];
    assert_eq!(s.flags.scaling_list_enabled_flag(), 1);
    assert_eq!(s.flags.sps_scaling_list_data_present_flag(), 1);
    // SAFETY: the pointer is to lists `std` keeps, alive until the end of the test.
    let lists = unsafe { &*s.pScalingLists };
    assert_eq!(
        lists.ScalingList8x8,
        pieria_headers::hevc::ScalingLists::DEFAULT.list_8x8
    );
    assert_eq!(lists.ScalingListDCCoef32x32, [16, 16]);
    let (_, sps, _) = sets("scaling");
    let sent = sps.scaling_list_data.unwrap();
    let std = StdSets::new(&[], &[&sps], &[], 1);
    // SAFETY: as above.
    let lists = unsafe { &*std.sps[0].pScalingLists };
    assert_eq!(lists.ScalingList32x32, sent.list_32x32);
    assert_eq!(lists.ScalingListDCCoef16x16, sent.dc_16x16);
}

#[test]
fn describes_short_term_sets_both_ways() {
    let (_, mut sps, _) = sets("sps-sets");
    // x265 sends its sets in full; the second as if predicted from the first, as H.265 lets a
    // set be, keeps its pictures and gains the syntax.
    let prediction = pieria_headers::hevc::InterRps {
        delta_idx_minus1: 0,
        delta_rps_sign: true,
        abs_delta_rps_minus1: 1,
        used_by_curr_pic_flag: 0b1011,
        use_delta_flag: 0b1111,
    };
    sps.short_term_ref_pic_sets[1].inter_ref_pic_set_prediction = Some(prediction);
    let std = StdSets::new(&[], &[&sps], &[], 1);
    let s = &std.sps[0];
    let count = sps.short_term_ref_pic_sets.len();
    assert!(count > 1);
    // SAFETY: the pointer is to the sets `std` keeps, alive until the end of the test.
    let sets = unsafe { std::slice::from_raw_parts(s.pShortTermRefPicSet, count) };
    for (std, set) in sets.iter().zip(&sps.short_term_ref_pic_sets) {
        assert_eq!(usize::from(std.num_negative_pics), set.negative.len());
        assert_eq!(usize::from(std.num_positive_pics), set.positive.len());
        let first = set.negative.first().map_or(0, |e| -e.delta_poc - 1);
        assert_eq!(i32::from(std.delta_poc_s0_minus1[0]), first);
        let used = set.negative.iter().filter(|e| e.used_by_curr_pic).count();
        assert_eq!(std.used_by_curr_pic_s0_flag.count_ones() as usize, used);
    }
    assert_eq!(sets[0].flags.inter_ref_pic_set_prediction_flag(), 0);
    let p = &sets[1];
    assert_eq!(p.flags.inter_ref_pic_set_prediction_flag(), 1);
    assert_eq!(p.flags.delta_rps_sign(), 1);
    assert_eq!(
        (p.abs_delta_rps_minus1, p.used_by_curr_pic_flag),
        (1, 0b1011)
    );
    assert_eq!(p.use_delta_flag, 0b1111);
}

#[test]
fn lists_slots_and_no_picture() {
    assert_eq!(
        std_list(&[3, 1]),
        [3, 1, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]
    );
    assert_eq!(std_list(&[]), [0xFF; 8]);
}
