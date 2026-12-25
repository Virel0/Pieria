use super::*;

#[test]
fn picks_the_lowest_level_that_fits_within_the_devices() {
    let at = |coded, fps, rate, max| level(coded, [fps, 1], rate, max);
    assert_eq!(at([1920, 1088], 30, 0, 12), Ok(Level { std: 5, idc: 120 }));
    assert_eq!(at([1920, 1088], 60, 0, 12), Ok(Level { std: 6, idc: 123 }));
    assert_eq!(
        at([1920, 1088], 30, 15_000_000, 12),
        Ok(Level { std: 6, idc: 123 })
    );
    assert_eq!(at([3840, 2160], 60, 0, 12), Ok(Level { std: 8, idc: 153 }));
    assert_eq!(at([640, 368], 30, 0, 12), Ok(Level { std: 2, idc: 63 }));
    assert!(at([1920, 1088], 30, 0, 4).is_err(), "past the device's 3.1");
    assert!(at([16_384, 16_384], 30, 0, 12).is_err());
}

#[test]
fn chooses_the_largest_blocks_and_tools_the_driver_honours() {
    // 32 and 64 coding tree blocks, 4 to 32 transforms, SAO and temporal MVP settable.
    let caps = H265Caps {
        ctb_sizes: 0b110,
        transform_block_sizes: 0b1111,
        std_syntax_flags: STD_SAO | STD_TEMPORAL_MVP,
    };
    let t = tools(&caps).unwrap();
    assert_eq!(
        (t.log2_ctb, t.log2_min_cb, t.log2_min_tb, t.log2_max_tb),
        (6, 3, 2, 5)
    );
    assert_eq!(t.depth, 4, "64 down to 4");
    assert!(t.sao && t.temporal_mvp);
    // 16x16 coding tree blocks and transforms from 8: coding blocks must be 16 too.
    let small = H265Caps {
        ctb_sizes: 0b1,
        transform_block_sizes: 0b0110,
        std_syntax_flags: 0,
    };
    let t = tools(&small).unwrap();
    assert_eq!(
        (t.log2_ctb, t.log2_min_cb, t.log2_min_tb, t.log2_max_tb),
        (4, 4, 3, 4)
    );
    assert_eq!(t.depth, 1);
    assert!(!t.sao && !t.temporal_mvp);
}

#[test]
fn refuses_block_sizes_no_stream_can_have() {
    let none = H265Caps::default();
    assert!(tools(&none).is_err());
    let only_32_transforms = H265Caps {
        ctb_sizes: 0b1,
        transform_block_sizes: 0b1000,
        std_syntax_flags: 0,
    };
    assert!(
        tools(&only_32_transforms).is_err(),
        "transforms past the 16 block"
    );
}

use crate::encode::{
    Codec, EncodeError, EncoderCaps, Plan, RATE_CONTROL_CBR, RATE_CONTROL_DISABLED,
    RATE_CONTROL_VBR, RateControl, Segment, Settings, check_h265_picture, h265_parameter_sets,
    pad_p010, plan_for,
};

/// An answer for H.265 Main encoding like NVIDIA's driver's
/// (`docs/observations/vulkan-video-capabilities.md`), with granularities and alignments as for
/// H.264, but coding tree blocks of 32 and 64 where that driver offers none past 32
/// (`docs/observations/vulkan-h265-encode.md`), so the larger is seen to be chosen.
fn nvidia() -> (EncoderCaps, H265Caps) {
    let caps = EncoderCaps {
        min_extent: [144, 48],
        max_extent: [8192, 8192],
        picture_granularity: [1, 1],
        input_granularity: [16, 16],
        max_dpb_slots: 16,
        max_active_references: 15,
        max_p_references: 4,
        bitstream_offset_alignment: 256,
        bitstream_size_alignment: 256,
        rate_control_modes: RATE_CONTROL_DISABLED | RATE_CONTROL_CBR | RATE_CONTROL_VBR,
        max_quality_levels: 5,
        max_bitrate: 120_000_000,
        feedback_flags: 0x7,
        max_level: 12,
        min_qp: 0,
        max_qp: 51,
    };
    let h265 = H265Caps {
        ctb_sizes: 0b110,
        transform_block_sizes: 0b1111,
        std_syntax_flags: STD_SAO | STD_TEMPORAL_MVP,
    };
    (caps, h265)
}

fn hd(rate_control: RateControl) -> Settings {
    Settings {
        width: 1920,
        height: 1080,
        frame_rate: [30, 1],
        rate_control,
        quality_level: 0,
        sample_aspect_ratio: None,
        gop: 60,
    }
}

#[test]
fn plans_1080p_h265_with_its_own_level_and_tools() {
    let (caps, h265) = nvidia();
    let plan = plan_for(
        Codec::Hevc10,
        &hd(RateControl::ConstantQp(28)),
        &caps,
        &h265,
    )
    .unwrap();
    assert_eq!(plan.codec, Codec::Hevc10);
    assert_eq!(plan.coded_extent, [1920, 1088]);
    assert_eq!(plan.level, Level { std: 5, idc: 120 });
    assert_eq!(plan.log2_max_poc_lsb, 6, "picture order counts up to 59");
    assert_eq!(plan.h265.map(|t| t.log2_ctb), Some(6));
    // Twice the 8-bit picture and 64 KiB of headroom, rounded to 256.
    assert_eq!(
        plan.bitstream_capacity,
        (2 * 1920 * 1088 * 3 / 2 + 65_536_u64).next_multiple_of(256)
    );
    let vbr = plan_for(Codec::Hevc, &hd(RateControl::Vbr(15_000_000)), &caps, &h265).unwrap();
    assert_eq!(
        vbr.level,
        Level { std: 8, idc: 153 },
        "a 30 Mbit/s peak past 5.0's 25"
    );
    let h264 = plan_for(Codec::H264, &hd(RateControl::ConstantQp(28)), &caps, &h265).unwrap();
    assert!(h264.h265.is_none());
}

#[test]
fn refuses_h265_past_the_devices_level_or_without_block_sizes() {
    let (mut caps, h265) = nvidia();
    caps.max_level = 4;
    let refused = plan_for(Codec::Hevc, &hd(RateControl::ConstantQp(28)), &caps, &h265);
    assert!(matches!(refused, Err(EncodeError::Unsupported(_))));
    let (caps, _) = nvidia();
    let none = H265Caps::default();
    let refused = plan_for(Codec::Hevc, &hd(RateControl::ConstantQp(28)), &caps, &none);
    assert!(matches!(refused, Err(EncodeError::Unsupported(_))));
}

const MAIN: &[u8] = include_bytes!("../../../tests/files/hevc-slices-176x144.h265");
const MAIN10: &[u8] = include_bytes!("../../../tests/files/hevc-main10-176x144.h265");

/// The stream's NAL units, each with its start code.
fn units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<usize> = data
        .windows(3)
        .enumerate()
        .filter(|(_, w)| *w == [0, 0, 1])
        .map(|(i, _)| if i > 0 && data[i - 1] == 0 { i - 1 } else { i })
        .collect();
    starts.push(data.len());
    starts.windows(2).map(|w| &data[w[0]..w[1]]).collect()
}

fn small() -> Settings {
    Settings {
        width: 176,
        height: 144,
        ..hd(RateControl::ConstantQp(28))
    }
}

/// The tools a stream's SPS was coded with, as a plan would name them.
fn tools_of(sets: &[u8]) -> Tools {
    let sps = units(sets)[1];
    let at = sps.iter().position(|&b| b == 1).unwrap() + 1;
    let sps =
        pieria_headers::hevc::parse_sequence(&sps[at..], &pieria_core::Limits::default()).unwrap();
    let log2_min_cb = sps.log2_min_luma_coding_block_size_minus3 + 3;
    let log2_min_tb = sps.log2_min_luma_transform_block_size_minus2 + 2;
    assert_eq!(
        sps.max_transform_hierarchy_depth_inter,
        sps.max_transform_hierarchy_depth_intra
    );
    Tools {
        log2_ctb: log2_min_cb + sps.log2_diff_max_min_luma_coding_block_size,
        log2_min_cb,
        log2_min_tb,
        log2_max_tb: log2_min_tb + sps.log2_diff_max_min_luma_transform_block_size,
        depth: sps.max_transform_hierarchy_depth_inter,
        amp: sps.amp_enabled,
        sao: sps.sample_adaptive_offset_enabled,
        temporal_mvp: sps.sps_temporal_mvp_enabled,
    }
}

/// A plan of `codec` for `settings`, with the tools `sets` were coded with.
fn plan_of(codec: Codec, settings: &Settings, sets: &[u8]) -> Plan {
    let (caps, h265) = nvidia();
    let mut plan = plan_for(codec, &hd(RateControl::ConstantQp(28)), &caps, &h265).unwrap();
    plan.settings = *settings;
    plan.h265 = Some(tools_of(sets));
    plan
}

#[test]
fn reads_h265_parameter_sets_for_the_codec_and_size() {
    let main = units(MAIN)[..3].concat();
    let main10 = units(MAIN10)[..3].concat();
    let plan = plan_of(Codec::Hevc, &small(), &main);
    let plan10 = plan_of(Codec::Hevc10, &small(), &main10);
    assert_eq!(h265_parameter_sets(&main, &plan), Ok(main.clone()));
    assert_eq!(h265_parameter_sets(&main10, &plan10), Ok(main10.clone()));
    let other = Err(EncodeError::Output(
        "an SPS for another profile, format or size",
    ));
    let as_main10 = Plan {
        codec: Codec::Hevc10,
        ..plan
    };
    assert_eq!(h265_parameter_sets(&main, &as_main10), other);
    let larger = Plan {
        settings: hd(RateControl::ConstantQp(28)),
        ..plan10
    };
    assert_eq!(h265_parameter_sets(&main10, &larger), other);
    let not_three = Err(EncodeError::Output("not one VPS, SPS and PPS"));
    let without_pps = units(MAIN)[..2].concat();
    assert_eq!(h265_parameter_sets(&without_pps, &plan), not_three);
    let with_picture = units(MAIN)[..4].concat();
    assert_eq!(h265_parameter_sets(&with_picture, &plan), not_three);
    assert!(h265_parameter_sets(&main[4..], &plan).is_err());
}

#[test]
fn refuses_h265_sets_coded_with_other_block_sizes_or_tools() {
    // What NVIDIA's driver did with a transform depth of 2 gave streams that couldn't be read:
    // any difference from the plan's tools is the driver's stream, not the one asked for.
    let main = units(MAIN)[..3].concat();
    let plan = plan_of(Codec::Hevc, &small(), &main);
    let tools = plan.h265.unwrap();
    let changes: [fn(&mut Tools); 9] = [
        |t| t.log2_ctb += 1,
        |t| t.log2_min_cb += 1,
        |t| t.log2_min_tb += 1,
        |t| t.log2_max_tb -= 1,
        |t| t.depth += 1,
        |t| t.amp = !t.amp,
        |t| t.sao = !t.sao,
        |t| t.temporal_mvp = !t.temporal_mvp,
        |t| t.log2_ctb -= 1,
    ];
    let refused = Err(EncodeError::Output(
        "an SPS with other block sizes or tools than asked",
    ));
    for (i, change) in changes.iter().enumerate() {
        let mut other = tools;
        change(&mut other);
        let asked = Plan {
            h265: Some(other),
            ..plan
        };
        assert_eq!(h265_parameter_sets(&main, &asked), refused, "change {i}");
    }
    let no_tools = Plan { h265: None, ..plan };
    assert_eq!(h265_parameter_sets(&main, &no_tools), refused);
}

#[test]
fn checks_each_h265_picture_is_of_its_kind() {
    let u = units(MAIN10);
    // IDR_N_LP, TRAIL_R, then a second segment's IDR_W_RADL and its RADL pictures.
    check_h265_picture(u[3], true).unwrap();
    check_h265_picture(u[4], false).unwrap();
    check_h265_picture(u[10], true).unwrap();
    check_h265_picture(u[11], false).unwrap();
    let wrong = Err(EncodeError::Output("a slice of the wrong kind"));
    assert_eq!(check_h265_picture(u[4], true), wrong);
    assert_eq!(check_h265_picture(u[3], false), wrong);
    let rasl = [0, 0, 1, 0x12, 0x01, 0xaf];
    assert_eq!(check_h265_picture(&rasl, false), wrong);
    let cra = [0, 0, 1, 0x2a, 0x01, 0xaf];
    assert_eq!(check_h265_picture(&cra, false), wrong);
    assert!(
        check_h265_picture(u[0], false).is_err(),
        "a VPS has no slice"
    );
    let at = u[4].iter().position(|&b| b == 1).unwrap();
    assert!(
        check_h265_picture(&u[4][at + 1..], false).is_err(),
        "no start code"
    );
}

#[test]
fn writes_an_h265_segment_led_by_its_parameter_sets() {
    let u = units(MAIN10);
    let sets = u[..3].concat();
    let mut out = Vec::new();
    let mut segment = Segment::for_codec(Codec::Hevc10, &mut out, &sets);
    segment.picture(u[3]).unwrap();
    segment.picture(u[4]).unwrap();
    assert!(
        segment.picture(u[10]).is_err(),
        "an IDR picture inside the segment"
    );
    assert_eq!(segment.pictures(), 2);
    assert_eq!(out, [&sets[..], u[3], u[4]].concat());
}

#[test]
fn pads_p010_by_repeating_the_edges() {
    // A 2x2 picture of 16-bit samples: luma 1 to 4, chroma pair (5, 6), into 4x4.
    let sample = |v: u16| v.to_le_bytes();
    let picture: Vec<u8> = [1, 2, 3, 4, 5, 6].iter().flat_map(|&v| sample(v)).collect();
    let mut out = vec![0u8; 4 * 4 * 3];
    pad_p010(&picture, [2, 2], [4, 4], &mut out);
    let words: Vec<u16> = out
        .chunks(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    assert_eq!(
        &words[..16],
        &[1, 2, 2, 2, 3, 4, 4, 4, 3, 4, 4, 4, 3, 4, 4, 4]
    );
    assert_eq!(&words[16..], &[5, 6, 5, 6, 5, 6, 5, 6]);
}
