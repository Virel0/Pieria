use pieria_core::Limits;
use pieria_gpu::encode::picture;
use pieria_headers::hevc::{
    SliceType, parse_picture, parse_sequence, parse_slice_header, parse_video,
};

use super::params::{picture_parameter, sequence_parameter, slice_parameter};
use super::*;
use crate::encode::h264::Targets;
use crate::encode::testing::{hevc, hevc_low_delay_b};
use crate::ffi::enc_hevc::{PICTURE_INVALID, RPS_ST_CURR_BEFORE};

fn unit(data: &[u8]) -> &[u8] {
    data.strip_prefix(&[0, 0, 0, 1]).unwrap()
}

#[test]
fn writes_parameter_sets_pieria_headers_reads_back() {
    let limits = Limits::default();
    for (codec, profile, depth) in [(Codec::Hevc, 1, 0), (Codec::Hevc10, 2, 2)] {
        let plan = hevc(codec, 1920, 1080);
        let vps = parse_video(unit(&vps(&plan)), &limits).unwrap();
        assert_eq!(vps.profile_tier_level.general.profile_idc, profile);
        assert_eq!(vps.profile_tier_level.general_level_idc, 120);
        let sps = parse_sequence(unit(&sps(&plan)), &limits).unwrap();
        let ptl = &sps.profile_tier_level;
        assert_eq!(
            (ptl.general.profile_idc, ptl.general_level_idc),
            (profile, 120)
        );
        assert!(ptl.general.progressive_source && ptl.general.frame_only_constraint);
        // Main streams also say they're Main 10 streams; flag j is bit 31 - j.
        let main10 = 1 << 29;
        let flags = if profile == 1 {
            1 << 30 | main10
        } else {
            main10
        };
        assert_eq!(ptl.general.compatibility_flags, flags);
        assert_eq!(
            (sps.bit_depth_luma_minus8, sps.bit_depth_chroma_minus8),
            (depth, depth)
        );
        assert_eq!(
            (
                sps.pic_width_in_luma_samples,
                sps.pic_height_in_luma_samples
            ),
            (1920, 1080)
        );
        assert_eq!(sps.cropped_size(), (1920, 1080));
        assert_eq!((sps.ctb_log2_size(), sps.min_cb_log2_size()), (6, 3));
        assert_eq!((sps.min_tb_log2_size(), sps.max_tb_log2_size()), (2, 5));
        assert!(sps.sample_adaptive_offset_enabled && sps.sps_temporal_mvp_enabled);
        assert_eq!(sps.short_term_ref_pic_sets.len(), 1);
        let timing = sps.vui.as_ref().unwrap().timing.as_ref().unwrap();
        assert_eq!((timing.num_units_in_tick, timing.time_scale), (1, 30));
        let pps = parse_picture(unit(&pps(&plan)), &sps).unwrap();
        assert_eq!(pps.init_qp_minus26, 4);
        assert!(!pps.cu_qp_delta_enabled && pps.tiles.is_none());
    }
}

#[test]
fn crops_pictures_that_arent_whole_coding_blocks() {
    let plan = hevc(Codec::Hevc, 1916, 1082);
    assert_eq!(plan.coded_extent, [1920, 1088]);
    let sps = parse_sequence(unit(&sps(&plan)), &Limits::default()).unwrap();
    assert_eq!(sps.conformance_window, Some([0, 2, 0, 3]));
    assert_eq!(sps.cropped_size(), (1916, 1082));
}

/// Parses picture `position`'s packed slice header, with a byte of slice data after it.
fn slice(plan: &Plan, position: u32) -> (pieria_headers::hevc::SliceHeader, u32) {
    let limits = Limits::default();
    let sps = parse_sequence(unit(&sps(plan)), &limits).unwrap();
    let pps = parse_picture(unit(&pps(plan)), &sps).unwrap();
    let pic = picture(position, 2, plan.log2_max_frame_num);
    let (mut bytes, bits) = slice_header(plan, &pic);
    assert_eq!(bits % 8, 0, "the header ends byte-aligned");
    bytes.extend([0xff; 4]);
    let header = parse_slice_header(unit(&bytes), &sps, &pps, None, &limits).unwrap();
    (header, bits)
}

#[test]
fn writes_slice_headers_as_long_as_they_say() {
    let plan = hevc(Codec::Hevc10, 1280, 720);
    let (idr, bits) = slice(&plan, 0);
    assert_eq!(idr.nal.nal_unit_type, IDR_W_RADL);
    assert_eq!(idr.slice_type, SliceType::I);
    assert!(idr.first_slice_segment_in_pic && idr.slice_sao_luma && idr.slice_sao_chroma);
    assert_eq!(u64::from(bits), 32 + idr.header_bits);
    let (p, bits) = slice(&plan, 7);
    assert_eq!(p.nal.nal_unit_type, TRAIL_R);
    assert_eq!(p.slice_type, SliceType::P);
    assert_eq!(p.slice_pic_order_cnt_lsb, 7);
    assert!(p.short_term_ref_pic_set_sps_flag && p.slice_temporal_mvp_enabled);
    assert!(!p.num_ref_idx_active_override);
    assert_eq!((p.five_minus_max_num_merge_cand, p.slice_qp_delta), (0, 0));
    assert_eq!(u64::from(bits), 32 + p.header_bits);
}

#[test]
fn fills_the_structures_as_the_headers_say() {
    let plan = hevc(Codec::Hevc10, 1920, 1080);
    let seq = sequence_parameter(&plan);
    assert_eq!((seq.general_profile_idc, seq.general_level_idc), (2, 120));
    assert_eq!(
        (
            seq.pic_width_in_luma_samples,
            seq.pic_height_in_luma_samples
        ),
        (1920, 1080)
    );
    // 4:2:0, 10-bit luma and chroma, SAO, temporal MVP and low delay, as a C compiler packs
    // them from libva's va_enc_hevc.h (with AMP as well: 0x19891).
    assert_eq!(seq.seq_fields, 0x19891 & !0x800);
    assert_eq!(seq.log2_diff_max_min_luma_coding_block_size, 3);
    // Timing, restriction, MVs over boundaries, restricted lists, MV lengths 15: 0x1efd8.
    assert_eq!(seq.vui_fields, 0x1efd8);
    let targets = Targets {
        reconstructed: 9,
        reference: Some(8),
        coded: 30,
    };
    let pic = picture(3, 0, plan.log2_max_frame_num);
    let parameter = picture_parameter(&plan, &pic, &targets);
    assert_eq!(
        (
            parameter.decoded_curr_pic.picture_id,
            parameter.decoded_curr_pic.pic_order_cnt
        ),
        (9, 3)
    );
    assert_eq!(
        (
            parameter.reference_frames[0].picture_id,
            parameter.reference_frames[0].pic_order_cnt
        ),
        (8, 2)
    );
    assert_eq!(parameter.reference_frames[1].flags, PICTURE_INVALID);
    assert_eq!(
        (parameter.coded_buf, parameter.collocated_ref_pic_index),
        (30, 0)
    );
    assert_eq!(parameter.nal_unit_type, TRAIL_R);
    // P picture (coding type 2), reference: 0x14.
    assert_eq!(parameter.pic_fields, 0x14);
    let slice = slice_parameter(&plan, &pic, &targets);
    assert_eq!(slice.num_ctu_in_slice, 30 * 17);
    assert_eq!(
        (slice.slice_type, slice.ref_pic_list0[0].picture_id),
        (SLICE_P, 8)
    );
    // Last slice, temporal MVP, SAO luma and chroma, collocated from list 0.
    assert_eq!(slice.slice_fields, 0x3071 & !0x1000);
    let idr = picture(0, 0, plan.log2_max_frame_num);
    let first = Targets {
        reference: None,
        ..targets
    };
    let parameter = picture_parameter(&plan, &idr, &first);
    // IDR, I picture (coding type 1), reference: 0x13.
    assert_eq!(
        (parameter.pic_fields, parameter.collocated_ref_pic_index),
        (0x13, 0xff)
    );
    assert_eq!(slice_parameter(&plan, &idr, &first).slice_fields & 0x10, 0);
}

#[test]
fn writes_low_delay_b_slice_headers() {
    for codec in [Codec::Hevc, Codec::Hevc10] {
        let plan = hevc_low_delay_b(codec, 1280, 720);
        let (idr, _) = slice(&plan, 0);
        assert_eq!(idr.slice_type, SliceType::I);
        let (b, bits) = slice(&plan, 5);
        assert_eq!(b.nal.nal_unit_type, TRAIL_R);
        assert_eq!(b.slice_type, SliceType::B);
        assert_eq!(b.slice_pic_order_cnt_lsb, 5);
        assert!(b.short_term_ref_pic_set_sps_flag && b.slice_temporal_mvp_enabled);
        assert!(!b.num_ref_idx_active_override);
        assert_eq!(
            (
                b.num_ref_idx_l0_active_minus1,
                b.num_ref_idx_l1_active_minus1
            ),
            (0, 0)
        );
        assert!(!b.mvd_l1_zero && b.collocated_from_l0);
        assert_eq!((b.five_minus_max_num_merge_cand, b.slice_qp_delta), (0, 0));
        assert_eq!(u64::from(bits), 32 + b.header_bits);
    }
}

#[test]
fn fills_low_delay_b_structures_with_list_1_repeating_list_0() {
    let plan = hevc_low_delay_b(Codec::Hevc, 1920, 1080);
    let targets = Targets {
        reconstructed: 9,
        reference: Some(8),
        coded: 30,
    };
    let pic = picture(3, 0, plan.log2_max_frame_num);
    let parameter = picture_parameter(&plan, &pic, &targets);
    let reference = parameter.reference_frames[0];
    assert_eq!(
        (
            reference.picture_id,
            reference.pic_order_cnt,
            reference.flags
        ),
        (8, 2, RPS_ST_CURR_BEFORE)
    );
    // Not an IDR picture, coding type 2 (no picture refers to a later one), reference: 0x14.
    assert_eq!(
        (parameter.pic_fields, parameter.collocated_ref_pic_index),
        (0x14, 0)
    );
    let slice = slice_parameter(&plan, &pic, &targets);
    assert_eq!(slice.slice_type, SLICE_B);
    assert_eq!(slice.ref_pic_list0[0], reference);
    assert_eq!(slice.ref_pic_list1[0], reference);
    assert_eq!(slice.ref_pic_list1[1].flags, PICTURE_INVALID);
    assert_eq!(
        (
            slice.num_ref_idx_l0_active_minus1,
            slice.num_ref_idx_l1_active_minus1
        ),
        (0, 0)
    );
    // Last slice, temporal MVP, SAO luma and chroma, collocated from list 0; mvd_l1_zero_flag
    // (bit 8) clear.
    assert_eq!(slice.slice_fields, 0x3071 & !0x1000);
    let idr = picture(0, 0, plan.log2_max_frame_num);
    let first = Targets {
        reference: None,
        ..targets
    };
    let idr_slice = slice_parameter(&plan, &idr, &first);
    assert_eq!(idr_slice.slice_type, SLICE_I);
    assert_eq!(idr_slice.ref_pic_list1[0].flags, PICTURE_INVALID);
}

#[test]
fn writes_the_pixels_shape_in_the_header_and_the_structure() {
    let mut plan = hevc(Codec::Hevc, 600, 480);
    plan.settings.sample_aspect_ratio = Some([64, 45]);
    let parsed = parse_sequence(unit(&sps(&plan)), &Limits::default()).unwrap();
    assert_eq!(parsed.vui.unwrap().sample_aspect_ratio(), Some((64, 45)));
    let seq = sequence_parameter(&plan);
    // As without a shape, with bit 0 set.
    assert_eq!(seq.vui_fields, 0x1efd9);
    let shape = (seq.aspect_ratio_idc, seq.sar_width, seq.sar_height);
    assert_eq!(shape, (255, 64, 45));
}
