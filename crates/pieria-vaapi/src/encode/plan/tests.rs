use super::*;
use crate::encode::testing::{full, h264, low_power, settings};

fn refusal(s: &Settings, caps: &Caps) -> String {
    match plan(s, Codec::H264, caps, false) {
        Err(EncodeError::Unsupported(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn plans_1080p_as_whole_macroblocks_with_pieria_writing_the_headers() {
    let plan = h264(1920, 1080);
    assert_eq!(plan.coded_extent, [1920, 1088]);
    assert_eq!(plan.level_idc, 40);
    assert_eq!(plan.max_bitrate, 0, "constant QP has no peak");
    assert_eq!((plan.log2_max_frame_num, plan.log2_max_poc_lsb), (6, 7));
    // 8,160 macroblocks of at most 400 bytes, and 64 KiB of headroom.
    assert_eq!(plan.coded_capacity, 3_329_536);
    assert_eq!(plan.headers, Headers::Pieria);
    assert_eq!(plan.packed_headers(), 0x7);
    assert!(plan.low_power);
    assert_eq!(plan.rate_control, rc::CQP);
}

#[test]
fn leaves_the_headers_to_a_driver_without_packed_headers() {
    let s = settings(1280, 720, RateControl::ConstantQp(30));
    let plan = plan(&s, Codec::H264, &full(), false).unwrap();
    assert_eq!(plan.headers, Headers::Driver);
    assert_eq!(plan.packed_headers(), packed::NONE);
    assert!(!plan.low_power);
    let asked = super::plan(&s, Codec::H264, &low_power(), true).unwrap();
    assert_eq!(asked.headers, Headers::Driver, "asked for the driver's");
    let some = Caps {
        packed_headers: packed::SEQUENCE | packed::PICTURE,
        ..low_power()
    };
    let partial = super::plan(&s, Codec::H264, &some, false).unwrap();
    assert_eq!(partial.headers, Headers::Driver, "slice headers missing");
}

#[test]
fn peaks_vbr_at_twice_its_average_and_cbr_at_its_rate() {
    let vbr = settings(1920, 1080, RateControl::Vbr(6_000_000));
    let plan_vbr = plan(&vbr, Codec::H264, &full(), false).unwrap();
    assert_eq!(plan_vbr.max_bitrate, 12_000_000);
    assert_eq!(plan_vbr.rate_control, rc::VBR);
    let cbr = settings(1920, 1080, RateControl::Cbr(6_000_000));
    let plan_cbr = plan(&cbr, Codec::H264, &full(), false).unwrap();
    assert_eq!(
        (plan_cbr.max_bitrate, plan_cbr.rate_control),
        (6_000_000, rc::CBR)
    );
    assert_eq!(plan_cbr.va_frame_rate(), Some(30 | 1 << 16));
}

#[test]
fn refuses_rate_control_the_driver_lacks() {
    let cbr = settings(1920, 1080, RateControl::Cbr(6_000_000));
    assert_eq!(
        refusal(&cbr, &low_power()),
        "the driver doesn't offer cbr rate control"
    );
    let none = Caps {
        rate_control: ATTRIB_NOT_SUPPORTED,
        ..low_power()
    };
    let qp = settings(1920, 1080, RateControl::ConstantQp(20));
    assert_eq!(
        refusal(&qp, &none),
        "the driver doesn't offer constant-qp rate control"
    );
}

#[test]
fn refuses_what_the_driver_says_it_cant_take() {
    let big = settings(4098, 2160, RateControl::ConstantQp(20));
    assert_eq!(
        refusal(&big, &low_power()),
        "a 4112x2160 picture is larger than the driver encodes"
    );
    let no_refs = Caps {
        max_ref_frames: 3 << 16,
        ..low_power()
    };
    assert!(refusal(&h264(640, 360).settings, &no_refs).contains("reference"));
    let no_420 = Caps {
        rt_formats: rt_format::YUV444,
        ..low_power()
    };
    assert!(refusal(&h264(640, 360).settings, &no_420).contains("4:2:0"));
    let mut fine = h264(640, 360).settings;
    fine.quality_level = 8;
    assert_eq!(
        refusal(&fine, &low_power()),
        "quality level 8 is past the driver's 7"
    );
    fine.quality_level = 7;
    assert!(plan(&fine, Codec::H264, &low_power(), false).is_ok());
}

#[test]
fn reduces_frame_rates_to_the_16_bits_libva_takes() {
    assert_eq!(va_frame_rate([60_000, 1_001]), Some(60_000 | 1_001 << 16));
    assert_eq!(va_frame_rate([120_000, 2_002]), Some(60_000 | 1_001 << 16));
    assert_eq!(va_frame_rate([100_000, 1]), None);
    let odd = Settings {
        frame_rate: [100_003, 3],
        ..settings(640, 360, RateControl::Cbr(1_000_000))
    };
    assert!(refusal(&odd, &full()).contains("16 bits"));
}

#[test]
fn refuses_settings_nothing_could_take() {
    let odd = settings(641, 360, RateControl::ConstantQp(20));
    assert!(matches!(
        plan(&odd, Codec::H264, &full(), false),
        Err(EncodeError::Invalid(_))
    ));
    let qp = settings(640, 360, RateControl::ConstantQp(52));
    assert!(matches!(
        plan(&qp, Codec::H264, &full(), false),
        Err(EncodeError::Invalid(_))
    ));
    let none = Settings {
        gop: 0,
        ..settings(640, 360, RateControl::ConstantQp(20))
    };
    assert!(matches!(
        plan(&none, Codec::H264, &full(), false),
        Err(EncodeError::Invalid(_))
    ));
}

#[test]
fn plans_hevc_in_whole_coding_blocks_at_its_bit_depth() {
    use crate::encode::testing::{hevc, hevc_low_power};
    let main = hevc(Codec::Hevc, 1916, 1082);
    assert_eq!(main.coded_extent, [1920, 1088]);
    assert_eq!(main.level_idc, 120);
    assert_eq!(main.coded_capacity, 3_329_536, "as H.264's at 8 bits");
    let main10 = hevc(Codec::Hevc10, 1920, 1080);
    assert_eq!(main10.coded_extent, [1920, 1080]);
    // 8,160 blocks of 400 bytes, a quarter more at 10 bits, and 64 KiB.
    assert_eq!(main10.coded_capacity, 8_160 * 500 + 65_536);
    let eight_bit_only = Caps {
        rt_formats: rt_format::YUV420,
        ..hevc_low_power()
    };
    let s = settings(1920, 1080, RateControl::ConstantQp(30));
    assert!(refusal_in(&s, Codec::Hevc10, &eight_bit_only).contains("bit depth"));
    assert!(plan(&s, Codec::Hevc, &eight_bit_only, false).is_ok());
}

fn refusal_in(s: &Settings, codec: Codec, caps: &Caps) -> String {
    match plan(s, codec, caps, false) {
        Err(EncodeError::Unsupported(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn refuses_drivers_that_want_both_lists_or_no_earlier_pictures() {
    use crate::ffi::enc::prediction;
    let s = h264(640, 360).settings;
    let previous = Caps {
        prediction_direction: prediction::PREVIOUS,
        ..low_power()
    };
    assert!(plan(&s, Codec::H264, &previous, false).is_ok());
    let both = Caps {
        prediction_direction: prediction::PREVIOUS | prediction::BI_NOT_EMPTY,
        ..low_power()
    };
    assert_eq!(
        refusal(&s, &both),
        "the driver wants both reference lists filled, and Pieria's P pictures use one"
    );
    let future = Caps {
        prediction_direction: prediction::FUTURE,
        ..low_power()
    };
    assert!(refusal(&s, &future).contains("earlier picture"));
}

#[test]
fn sends_h265_inter_pictures_as_low_delay_b_where_the_driver_wants_both_lists() {
    use crate::encode::testing::{hevc_both_lists, hevc_low_power};
    use crate::ffi::enc::prediction;
    let s = settings(1280, 720, RateControl::ConstantQp(30));
    for codec in [Codec::Hevc, Codec::Hevc10] {
        let both = plan(&s, codec, &hevc_both_lists(), false).unwrap();
        assert!(both.low_delay_b);
        for direction in [prediction::PREVIOUS, crate::ffi::ATTRIB_NOT_SUPPORTED] {
            let one = Caps {
                prediction_direction: direction,
                ..hevc_low_power()
            };
            assert!(!plan(&s, codec, &one, false).unwrap().low_delay_b);
        }
        let future = Caps {
            prediction_direction: prediction::FUTURE | prediction::BI_NOT_EMPTY,
            ..hevc_low_power()
        };
        assert!(refusal_in(&s, codec, &future).contains("earlier picture"));
    }
    assert!(!h264(640, 360).low_delay_b);
}

#[test]
fn leaves_slice_headers_to_the_driver_under_rate_control() {
    let packs = Caps {
        packed_headers: packed::SEQUENCE | packed::PICTURE | packed::SLICE,
        ..full()
    };
    for rc in [RateControl::Cbr(4_000_000), RateControl::Vbr(4_000_000)] {
        let s = settings(1280, 720, rc);
        let plan = plan(&s, Codec::H264, &packs, false).unwrap();
        assert_eq!(plan.headers, Headers::ParameterSets);
        assert_eq!(plan.packed_headers(), packed::SEQUENCE | packed::PICTURE);
    }
    let qp = settings(1280, 720, RateControl::ConstantQp(24));
    assert_eq!(
        plan(&qp, Codec::H264, &packs, false).unwrap().headers,
        Headers::Pieria
    );
    let sets_only = Caps {
        packed_headers: packed::SEQUENCE | packed::PICTURE,
        ..full()
    };
    let cbr = settings(1280, 720, RateControl::Cbr(4_000_000));
    let plan_sets = plan(&cbr, Codec::H264, &sets_only, false).unwrap();
    assert_eq!(plan_sets.headers, Headers::ParameterSets);
}

#[test]
fn takes_hevc_only_with_pieria_s_headers_and_the_driver_at_constant_qp() {
    use crate::encode::testing::hevc_low_power;
    let qp = settings(1280, 720, RateControl::ConstantQp(30));
    let ok = plan(&qp, Codec::Hevc, &hevc_low_power(), false).unwrap();
    assert_eq!(ok.headers, Headers::Pieria);
    // libva's H.265 sequence parameters can't carry the SPS's POC length or reference picture
    // sets, so a driver writing the slice headers would write them against another SPS.
    let none = Caps {
        packed_headers: packed::NONE,
        ..hevc_low_power()
    };
    assert!(refusal_in(&qp, Codec::Hevc, &none).contains("packed"));
    assert!(matches!(
        plan(&qp, Codec::Hevc10, &hevc_low_power(), true),
        Err(EncodeError::Unsupported(_))
    ));
    // Under the driver's rate control the slice QP would be the driver's, and libva has no way to
    // say it rewrites a packed slice header: at a bitrate the driver is asked for constant QP all the
    // same, and Pieria picks each picture's. One that offers no constant QP is refused.
    let all = Caps {
        rate_control: rc::CQP | rc::CBR | rc::VBR,
        ..hevc_low_power()
    };
    let no_constant_qp = Caps {
        rate_control: rc::CBR | rc::VBR,
        ..hevc_low_power()
    };
    for rc in [RateControl::Cbr(4_000_000), RateControl::Vbr(4_000_000)] {
        let s = settings(1280, 720, rc);
        let ok = plan(&s, Codec::Hevc, &all, false).unwrap();
        assert_eq!((ok.headers, ok.rate_control), (Headers::Pieria, rc::CQP));
        let why = refusal_in(&s, Codec::Hevc, &no_constant_qp);
        assert!(why.contains("rate control"), "{why}");
    }
}
