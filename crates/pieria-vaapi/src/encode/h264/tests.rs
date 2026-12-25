use pieria_core::Limits;
use pieria_gpu::encode::picture;
use pieria_headers::h264::{PicOrderCntType, parse_picture, parse_sequence, parse_slice_header};

use super::*;
use crate::encode::testing::h264;

/// The NAL unit of Annex B `data`, without its start code.
fn unit(data: &[u8]) -> &[u8] {
    data.strip_prefix(&[0, 0, 0, 1]).unwrap()
}

#[test]
fn writes_a_sequence_parameter_set_pieria_headers_reads_back() {
    let plan = h264(1920, 1080);
    let sps = parse_sequence(unit(&sps(&plan)), &Limits::default()).unwrap();
    assert_eq!(
        (sps.profile_idc, sps.level_idc, sps.chroma_format_idc),
        (100, 40, 1)
    );
    assert_eq!(
        (sps.bit_depth_luma_minus8, sps.bit_depth_chroma_minus8),
        (0, 0)
    );
    assert_eq!(sps.max_num_ref_frames, 1);
    assert!(sps.frame_mbs_only && sps.direct_8x8_inference);
    assert_eq!(sps.cropped_size(), (1920, 1080));
    assert_eq!(sps.crop, Some([0, 0, 0, 4]));
    assert_eq!(sps.log2_max_frame_num_minus4 + 4, plan.log2_max_frame_num);
    assert_eq!(
        sps.pic_order_cnt,
        PicOrderCntType::Lsb {
            log2_max_pic_order_cnt_lsb_minus4: plan.log2_max_poc_lsb - 4
        }
    );
    let vui = sps.vui.unwrap();
    let timing = vui.timing.unwrap();
    assert_eq!((timing.num_units_in_tick, timing.time_scale), (1, 60));
    assert!(timing.fixed_frame_rate);
    let restriction = vui.restriction.unwrap();
    assert_eq!(
        (
            restriction.max_num_reorder_frames,
            restriction.max_dec_frame_buffering
        ),
        (0, 1)
    );
}

#[test]
fn leaves_out_cropping_where_the_picture_is_whole_macroblocks() {
    let plan = h264(1280, 720);
    let sps = parse_sequence(unit(&sps(&plan)), &Limits::default()).unwrap();
    assert_eq!(sps.crop, None);
    assert_eq!(sps.cropped_size(), (1280, 720));
}

#[test]
fn writes_a_picture_parameter_set_for_cabac_at_the_constant_qp() {
    let plan = h264(640, 360);
    let limits = Limits::default();
    let sps = parse_sequence(unit(&sps(&plan)), &limits).unwrap();
    let pps = parse_picture(unit(&pps(&plan)), &sps, &limits).unwrap();
    assert!(pps.entropy_coding_mode && pps.transform_8x8_mode);
    assert!(pps.deblocking_filter_control_present);
    assert_eq!(pps.pic_init_qp_minus26, 0);
    assert_eq!(pps.num_ref_idx_l0_default_active_minus1, 0);
    assert!(!pps.weighted_pred && pps.slice_groups.is_none());
}

/// Parses the packed slice header of picture `position` of segment `segment`, with a byte of
/// slice data after it.
fn slice(plan: &Plan, position: u32, segment: u64) -> (pieria_headers::h264::SliceHeader, u32) {
    let limits = Limits::default();
    let sps = parse_sequence(unit(&sps(plan)), &limits).unwrap();
    let pps = parse_picture(unit(&pps(plan)), &sps, &limits).unwrap();
    let pic = picture(position, segment, plan.log2_max_frame_num);
    let (mut bytes, bits) = slice_header(plan, &pic);
    bytes.extend([0xff; 4]);
    let header = parse_slice_header(unit(&bytes), &sps, &pps, &limits).unwrap();
    (header, bits)
}

#[test]
fn writes_an_idr_slice_header_as_long_as_it_says() {
    let plan = h264(1920, 1080);
    let (header, bits) = slice(&plan, 0, 3);
    assert!(header.idr);
    assert_eq!(header.nal_ref_idc, 3);
    assert_eq!(header.slice_type % 5, 2);
    assert_eq!((header.frame_num, header.pic_order_cnt_lsb), (0, 0));
    assert_eq!(header.idr_pic_id, 3);
    // The packed header starts with a four-byte start code; header_bits counts from the NAL
    // unit's header byte.
    assert_eq!(u64::from(bits), 32 + header.header_bits);
}

#[test]
fn writes_p_slice_headers_referring_to_the_picture_before() {
    let plan = h264(1920, 1080);
    let (header, bits) = slice(&plan, 5, 0);
    assert!(!header.idr);
    assert_eq!(header.slice_type % 5, 0);
    assert_eq!((header.frame_num, header.pic_order_cnt_lsb), (5, 10));
    assert!(!header.num_ref_idx_active_override && !header.ref_pic_list_modification_l0);
    assert_eq!((header.cabac_init_idc, header.slice_qp_delta), (0, 0));
    assert_eq!(header.disable_deblocking_filter_idc, 0);
    assert_eq!(u64::from(bits), 32 + header.header_bits);
}

#[test]
fn fills_the_sequence_structure_as_the_header_says() {
    let plan = h264(1920, 1080);
    let seq = sequence_parameter(&plan);
    assert_eq!(
        (seq.picture_width_in_mbs, seq.picture_height_in_mbs),
        (120, 68)
    );
    assert_eq!(seq.level_idc, 40);
    assert_eq!(
        (seq.intra_period, seq.intra_idr_period, seq.ip_period),
        (60, 60, 1)
    );
    // The bit fields as a C compiler packs them for these values (libva's va_enc_h264.h):
    // chroma 1, frames only, direct 8x8, log2_max_frame_num_minus4 2, log2 POC minus4 3.
    assert_eq!(seq.seq_fields, 0x1 | 0x4 | 0x20 | (2 << 6) | (3 << 12));
    assert_eq!(
        (seq.frame_cropping_flag, seq.frame_crop_bottom_offset),
        (1, 4)
    );
    // timing, restriction, mv lengths 15 and 15, fixed rate, mvs over boundaries: 0xaf7e as
    // compiled from the header.
    assert_eq!(seq.vui_fields, 0xaf7e);
    assert_eq!((seq.num_units_in_tick, seq.time_scale), (1, 60));
}

#[test]
fn points_p_pictures_at_the_reconstruction_before() {
    let plan = h264(1920, 1080);
    let targets = Targets {
        reconstructed: 11,
        reference: Some(10),
        coded: 20,
    };
    let pic = picture(1, 0, plan.log2_max_frame_num);
    let parameter = picture_parameter(&plan, &pic, &targets);
    assert_eq!(parameter.curr_pic.picture_id, 11);
    assert_eq!(parameter.coded_buf, 20);
    assert_eq!(parameter.reference_frames[0].picture_id, 10);
    assert_eq!(parameter.reference_frames[0].top_field_order_cnt, 0);
    assert_eq!(parameter.reference_frames[1].flags, PICTURE_INVALID);
    // reference, CABAC, 8x8 transform and deblocking control: 0x30a, and 0x30b for an IDR
    // picture, as compiled from the header.
    assert_eq!(parameter.pic_fields, 0x30a);
    let slice = slice_parameter(&plan, &pic, &targets);
    assert_eq!(slice.num_macroblocks, 120 * 68);
    assert_eq!(slice.ref_pic_list0[0].picture_id, 10);
    assert_eq!(slice.ref_pic_list0[1].picture_id, INVALID_ID);
    let idr = picture(0, 1, plan.log2_max_frame_num);
    let first = Targets {
        reference: None,
        ..targets
    };
    assert_eq!(picture_parameter(&plan, &idr, &first).pic_fields, 0x30b);
    assert_eq!(
        slice_parameter(&plan, &idr, &first).ref_pic_list0[0].flags,
        PICTURE_INVALID
    );
}

#[test]
fn writes_the_pixels_shape_in_the_header_and_the_structure() {
    let mut plan = h264(600, 480);
    plan.settings.sample_aspect_ratio = Some([64, 45]);
    let parsed = parse_sequence(unit(&sps(&plan)), &Limits::default()).unwrap();
    assert_eq!(parsed.vui.unwrap().sample_aspect_ratio, Some((64, 45)));
    let seq = sequence_parameter(&plan);
    // As without a shape, with bit 0 set.
    assert_eq!(seq.vui_fields, 0xaf7f);
    let shape = (seq.aspect_ratio_idc, seq.sar_width, seq.sar_height);
    assert_eq!(shape, (255, 64, 45));
}
