use super::*;

/// What one NVIDIA driver answered for H.264 High 4:2:0 8-bit encoding
/// (`docs/observations/vulkan-video-capabilities.md`), with the granularities, alignments and
/// QP range a driver gives.
fn nvidia() -> EncoderCaps {
    EncoderCaps {
        min_extent: [160, 64],
        max_extent: [4096, 4096],
        picture_granularity: [1, 1],
        input_granularity: [16, 16],
        max_dpb_slots: 17,
        max_active_references: 16,
        max_p_references: 4,
        bitstream_offset_alignment: 256,
        bitstream_size_alignment: 256,
        rate_control_modes: RATE_CONTROL_DISABLED | RATE_CONTROL_CBR | RATE_CONTROL_VBR,
        max_quality_levels: 5,
        max_bitrate: 120_000_000,
        feedback_flags: 0x7,
        max_level: 18,
        min_qp: 0,
        max_qp: 51,
    }
}

fn settings(width: u32, height: u32, fps: u32, rate_control: RateControl) -> Settings {
    Settings {
        width,
        height,
        frame_rate: [fps, 1],
        rate_control,
        quality_level: 0,
        sample_aspect_ratio: None,
        gop: 60,
    }
}

fn hd() -> Settings {
    settings(1920, 1080, 30, RateControl::ConstantQp(26))
}

fn refusal(s: &Settings, caps: &EncoderCaps) -> String {
    match plan(s, caps) {
        Err(EncodeError::Unsupported(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn plans_1080p_as_whole_macroblocks_cropped_back() {
    let plan = plan(&hd(), &nvidia()).unwrap();
    assert_eq!(plan.coded_extent, [1920, 1088]);
    assert_eq!(plan.level, Level { std: 10, idc: 40 });
    assert_eq!(plan.max_bitrate, 0, "constant QP has no peak");
    assert_eq!((plan.log2_max_frame_num, plan.log2_max_poc_lsb), (6, 7));
    // 8,160 macroblocks of at most 400 bytes and 64 KiB of headroom, rounded to 256.
    assert_eq!(plan.bitstream_capacity, 3_329_536);
    assert_eq!(plan.bitstream_capacity % 256, 0);
}

#[test]
fn picks_the_lowest_level_that_fits() {
    let level = |w, h, fps, rc| plan(&settings(w, h, fps, rc), &nvidia()).unwrap().level.idc;
    let qp = RateControl::ConstantQp(26);
    assert_eq!(
        level(176, 144, 15, qp),
        10,
        "99 macroblocks at 15 per second is level 1"
    );
    assert_eq!(level(640, 360, 25, qp), 30);
    assert_eq!(level(1280, 720, 30, qp), 31);
    assert_eq!(level(1920, 1080, 60, qp), 42);
    assert_eq!(level(3840, 2160, 30, qp), 51);
    assert_eq!(level(4096, 2160, 60, qp), 52);
    // Level 4's 20 Mbit/s (25 at High's factor) doesn't hold a 30 Mbit/s peak; 4.1's does.
    assert_eq!(level(1920, 1080, 30, RateControl::Cbr(30_000_000)), 41);
    assert_eq!(level(1920, 1080, 30, RateControl::Vbr(12_000_000)), 40);
    assert_eq!(
        level(1920, 1080, 30, RateControl::Vbr(13_000_000)),
        41,
        "a 26 Mbit/s peak"
    );
}

#[test]
fn caps_the_peak_of_vbr_at_the_device_maximum() {
    let cbr = plan(
        &settings(1920, 1080, 30, RateControl::Cbr(8_000_000)),
        &nvidia(),
    );
    assert_eq!(cbr.unwrap().max_bitrate, 8_000_000);
    let vbr = plan(
        &settings(1920, 1080, 30, RateControl::Vbr(8_000_000)),
        &nvidia(),
    );
    assert_eq!(vbr.unwrap().max_bitrate, 16_000_000);
    let near = plan(
        &settings(3840, 2160, 30, RateControl::Vbr(100_000_000)),
        &nvidia(),
    );
    assert_eq!(near.unwrap().max_bitrate, 120_000_000);
}

#[test]
fn refuses_what_the_device_answered_it_cannot_do() {
    let caps = nvidia();
    assert!(
        refusal(
            &settings(4200, 1080, 30, RateControl::ConstantQp(26)),
            &caps
        )
        .contains("4208x1088")
    );
    assert!(refusal(&settings(128, 64, 30, RateControl::ConstantQp(26)), &caps).contains("sizes"));
    let mut fast = hd();
    fast.quality_level = 5;
    assert!(refusal(&fast, &caps).contains("quality level 5"));
    assert!(
        refusal(
            &settings(1920, 1080, 30, RateControl::Cbr(200_000_000)),
            &caps
        )
        .contains("200000000")
    );
    let intel = EncoderCaps {
        rate_control_modes: RATE_CONTROL_DISABLED,
        max_bitrate: 0,
        ..caps
    };
    assert!(refusal(&settings(1920, 1080, 30, RateControl::Vbr(1)), &intel).contains("vbr"));
    let narrow_qp = EncoderCaps {
        min_qp: 10,
        max_qp: 40,
        ..caps
    };
    assert!(
        refusal(
            &settings(1920, 1080, 30, RateControl::ConstantQp(5)),
            &narrow_qp
        )
        .contains("QP 5")
    );
    let no_refs = EncoderCaps {
        max_dpb_slots: 1,
        ..caps
    };
    assert!(refusal(&hd(), &no_refs).contains("reference"));
    let no_feedback = EncoderCaps {
        feedback_flags: 0x1,
        ..caps
    };
    assert!(refusal(&hd(), &no_feedback).contains("bitstream"));
    let low_level = EncoderCaps {
        max_level: 9,
        ..caps
    };
    assert!(refusal(&hd(), &low_level).contains("level"));
    let odd_granularity = EncoderCaps {
        input_granularity: [24, 16],
        ..caps
    };
    assert!(refusal(&hd(), &odd_granularity).contains("granularity"));
    let huge_alignment = EncoderCaps {
        bitstream_size_alignment: 1 << 21,
        ..caps
    };
    assert!(refusal(&hd(), &huge_alignment).contains("alignment"));
    assert!(refusal(&hd(), &EncoderCaps::default()).contains("sizes"));
}

#[test]
fn rounds_to_the_coarsest_granularity() {
    let caps = EncoderCaps {
        picture_granularity: [32, 64],
        ..nvidia()
    };
    assert_eq!(plan(&hd(), &caps).unwrap().coded_extent, [1920, 1088]);
    let caps = EncoderCaps {
        picture_granularity: [64, 64],
        ..nvidia()
    };
    assert_eq!(
        plan(
            &settings(1000, 1000, 30, RateControl::ConstantQp(20)),
            &caps
        )
        .unwrap()
        .coded_extent,
        [1024, 1024]
    );
}

#[test]
fn refuses_settings_nothing_could_encode() {
    let invalid = |s: Settings| matches!(plan(&s, &nvidia()), Err(EncodeError::Invalid(_)));
    assert!(invalid(settings(
        1921,
        1080,
        30,
        RateControl::ConstantQp(26)
    )));
    assert!(invalid(settings(0, 1080, 30, RateControl::ConstantQp(26))));
    assert!(invalid(settings(
        16_882,
        1080,
        30,
        RateControl::ConstantQp(26)
    )));
    assert!(invalid(settings(
        1920,
        u32::MAX - 1,
        30,
        RateControl::ConstantQp(26)
    )));
    assert!(invalid(settings(
        1920,
        1080,
        0,
        RateControl::ConstantQp(26)
    )));
    assert!(invalid(settings(
        1920,
        1080,
        30,
        RateControl::ConstantQp(52)
    )));
    assert!(invalid(settings(1920, 1080, 30, RateControl::Cbr(0))));
    assert!(invalid(Settings { gop: 0, ..hd() }));
    assert!(invalid(Settings {
        frame_rate: [u32::MAX, 1],
        ..hd()
    }));
}

#[test]
fn sizes_frame_numbers_to_the_segment() {
    assert_eq!(h264::log2_at_least(1), 4);
    assert_eq!(h264::log2_at_least(15), 4);
    assert_eq!(h264::log2_at_least(16), 5);
    assert_eq!(h264::log2_at_least(60), 6);
    assert_eq!(h264::log2_at_least(1 << 20), 16);
}

#[test]
fn lays_out_a_closed_segment() {
    let first = picture(0, 7, 6);
    assert_eq!(
        first,
        Picture {
            idr: true,
            frame_num: 0,
            poc: 0,
            idr_pic_id: 7,
            setup_slot: 0,
            reference_slot: None,
        }
    );
    let next = picture(1, 7, 6);
    assert_eq!((next.idr, next.frame_num, next.poc), (false, 1, 2));
    assert_eq!((next.setup_slot, next.reference_slot), (1, Some(0)));
    let later = picture(2, 7, 6);
    assert_eq!((later.setup_slot, later.reference_slot), (0, Some(1)));
    assert_eq!(picture(70, 0, 6).frame_num, 6, "frame_num wraps at 64");
    assert_eq!(
        picture(0, 65_537, 4).idr_pic_id,
        1,
        "idr_pic_id wraps at 65,536"
    );
    assert_ne!(picture(0, 1, 4).idr_pic_id, picture(0, 2, 4).idr_pic_id);
}

/// The test stream's NAL units, each with its start code (and a zero byte before it, for a
/// four-byte one).
fn units(data: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = (0..data.len() - 2)
        .filter(|&i| data[i..i + 3] == [0, 0, 1])
        .map(|i| if i > 0 && data[i - 1] == 0 { i - 1 } else { i })
        .collect();
    let ends = starts.iter().skip(1).copied().chain([data.len()]);
    starts.iter().zip(ends).map(|(&s, e)| &data[s..e]).collect()
}

const STREAM: &[u8] = include_bytes!("../../tests/files/high-176x144.h264");

fn small() -> Settings {
    settings(176, 144, 15, RateControl::ConstantQp(26))
}

/// The stream as an encoder hands it over: the parameter sets, then each picture.
fn parts() -> (Vec<u8>, Vec<Vec<u8>>) {
    let units = units(STREAM);
    assert_eq!(units.len(), 6, "SPS, PPS, SEI, IDR, P, P");
    let params = [units[0], units[1]].concat();
    let pictures = vec![
        [units[2], units[3]].concat(),
        units[4].to_vec(),
        units[5].to_vec(),
    ];
    (params, pictures)
}

#[test]
fn reads_parameter_sets_for_the_settings() {
    let (params, _) = parts();
    let sets = parameter_sets(&params, &small()).unwrap();
    assert_eq!(sets.bytes, params);
    assert_eq!(
        (sets.sps.width, sets.sps.height, sets.sps.profile_idc),
        (176, 144, 100)
    );
    let wrong_size = settings(176, 128, 15, RateControl::ConstantQp(26));
    assert_eq!(
        parameter_sets(&params, &wrong_size),
        Err(EncodeError::Output(
            "an SPS for another profile, format or size"
        ))
    );
    let (sps, pps) = params.split_at(units(&params)[0].len());
    let swapped = [pps, sps].concat();
    assert!(parameter_sets(&swapped, &small()).is_err());
    assert!(parameter_sets(sps, &small()).is_err(), "no PPS");
    assert!(
        parameter_sets(&params[4..], &small()).is_err(),
        "no start code"
    );
    assert!(parameter_sets(&[params.as_slice(), &params].concat(), &small()).is_err());
    assert!(parameter_sets(&[], &small()).is_err());
}

#[test]
fn checks_each_picture_is_of_its_kind() {
    let (_, pictures) = parts();
    assert_eq!(check_picture(&pictures[0], true), Ok(()), "SEI then IDR");
    assert_eq!(check_picture(&pictures[1], false), Ok(()));
    assert!(
        check_picture(&pictures[0], false).is_err(),
        "an IDR where a P was due"
    );
    assert!(
        check_picture(&pictures[1], true).is_err(),
        "a P where an IDR was due"
    );
    assert!(
        check_picture(&pictures[1][3..], false).is_err(),
        "no start code"
    );
    assert!(
        check_picture(&[0, 0, 0, 1, 0x06, 0x05], true).is_err(),
        "SEI alone"
    );
    assert!(check_picture(&[], true).is_err());
}

#[test]
fn writes_a_segment_that_starts_with_its_parameter_sets() {
    let (params, pictures) = parts();
    let mut out = Vec::new();
    let mut segment = Segment::new(&mut out, &params);
    for picture in &pictures {
        segment.picture(picture).unwrap();
    }
    assert_eq!(
        (segment.pictures(), segment.bytes()),
        (3, STREAM.len() as u64)
    );
    assert_eq!(
        out, STREAM,
        "the parameter sets once, then the pictures as given"
    );
    assert!(pieria_headers::h264::starts_keyframe(&out));
    let mut out = Vec::new();
    let mut segment = Segment::new(&mut out, &params);
    assert!(
        segment.picture(&pictures[1]).is_err(),
        "a segment starts with an IDR picture"
    );
    assert_eq!(segment.bytes(), 0);
}

#[test]
fn reports_a_failed_write() {
    struct Full;
    impl std::io::Write for Full {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (params, pictures) = parts();
    let mut out = Full;
    let mut segment = Segment::new(&mut out, &params);
    assert_eq!(
        segment.picture(&pictures[0]),
        Err(EncodeError::Write(std::io::ErrorKind::StorageFull))
    );
}

#[test]
fn pads_nv12_by_repeating_the_edges() {
    // 4x2 luma, one row of two chroma pairs, padded to 6x4.
    let picture = [1, 2, 3, 4, 5, 6, 7, 8, 10, 20, 30, 40];
    let mut out = [0u8; 36];
    pad_nv12(&picture, [4, 2], [6, 4], &mut out);
    let luma = [
        1, 2, 3, 4, 4, 4, //
        5, 6, 7, 8, 8, 8, //
        5, 6, 7, 8, 8, 8, //
        5, 6, 7, 8, 8, 8,
    ];
    let chroma = [10, 20, 30, 40, 30, 40, 10, 20, 30, 40, 30, 40];
    assert_eq!(&out[..24], &luma);
    assert_eq!(&out[24..], &chroma);
    let mut same = [0u8; 12];
    pad_nv12(&picture, [4, 2], [4, 2], &mut same);
    assert_eq!(same, picture, "no padding needed");
}

#[test]
fn padding_never_reads_or_writes_past_its_buffers() {
    let mut out = [9u8; 10];
    pad_nv12(&[1, 2, 3], [4, 2], [6, 4], &mut out);
    pad_nv12(&[1; 12], [4, 2], [2, 2], &mut out);
    pad_nv12(&[1; 12], [0, 0], [6, 4], &mut out);
}
