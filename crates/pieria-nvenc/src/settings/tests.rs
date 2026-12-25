use super::*;

pub(crate) fn settings() -> Settings {
    Settings {
        width: 1920,
        height: 1080,
        frame_rate: [30, 1],
        rate_control: RateControl::ConstantQp(23),
        gop: 60,
        preset: 4,
        tuning: Tuning::HighQuality,
        lookahead: 0,
        adaptive_quantisation: false,
        sample_aspect_ratio: None,
    }
}

/// A configuration as a preset might give it: B pictures, AUDs and repeated parameter sets on,
/// spatial AQ on, lookahead on.
fn preset_config() -> Config {
    let mut config = EMPTY_CONFIG;
    config.gop_length = 250;
    config.frame_interval_p = 3;
    config.h264.flags = ffi::H264_REPEAT_SPSPPS | ffi::H264_OUTPUT_AUD;
    config.rc_params.rate_control_mode = ffi::RC_VBR;
    config.rc_params.flags = ffi::RC_ENABLE_AQ | ffi::RC_ENABLE_LOOKAHEAD;
    config.rc_params.lookahead_depth = 8;
    config
}

#[test]
fn takes_ordinary_settings() {
    settings().check().unwrap();
    let mut s = settings();
    s.rate_control = RateControl::Vbr(2_147_483_647);
    s.lookahead = 31;
    s.preset = 7;
    s.check().unwrap();
}

#[test]
fn refuses_settings_no_encoder_could_take() {
    let changes: [fn(&mut Settings); 12] = [
        |s| s.width = 1921,
        |s| s.height = 0,
        |s| s.width = 4098,
        |s| s.frame_rate = [30, 0],
        |s| s.frame_rate = [0, 1],
        |s| s.gop = 0,
        |s| s.preset = 0,
        |s| s.preset = 8,
        |s| s.lookahead = 32,
        |s| s.rate_control = RateControl::ConstantQp(52),
        |s| s.rate_control = RateControl::Cbr(0),
        |s| s.rate_control = RateControl::Vbr(2_147_483_648),
    ];
    for (i, change) in changes.iter().enumerate() {
        let mut s = settings();
        change(&mut s);
        assert!(matches!(s.check(), Err(Error::Settings(_))), "change {i}");
    }
}

#[test]
fn sizes_follow_the_picture() {
    let s = settings();
    assert_eq!(s.frame_bytes(), 1920 * 1080 * 3 / 2);
    // 120 x 68 macroblocks of at most 400 bytes, and 64 KiB for headers.
    let max = s.max_picture_bytes(&Limits::default()).unwrap();
    assert_eq!(max, 120 * 68 * 400 + 65_536);
    let tight = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    assert!(s.max_picture_bytes(&tight).is_err());
    assert_eq!(s.slots(), 4);
    assert_eq!(Settings { lookahead: 31, ..s }.slots(), 35);
}

#[test]
fn segments_start_every_gop_pictures() {
    let s = Settings {
        gop: 3,
        ..settings()
    };
    let starts: Vec<u64> = (0..10).filter(|&i| s.starts_segment(i)).collect();
    assert_eq!(starts, [0, 3, 6, 9]);
}

#[test]
fn configures_ipp_segments_without_parameter_sets_in_pictures() {
    let mut config = preset_config();
    configure(&mut config, &settings());
    assert_eq!(config.version, ffi::CONFIG_VER);
    assert_eq!(config.profile_guid, ffi::H264_PROFILE_HIGH);
    assert_eq!((config.gop_length, config.h264.idr_period), (60, 60));
    assert_eq!(config.frame_interval_p, 1, "no B pictures");
    assert_eq!(config.h264.flags, ffi::H264_DISABLE_SPSPPS);
    let rc = config.rc_params;
    assert_eq!(rc.rate_control_mode, ffi::RC_CONSTQP);
    assert_eq!((rc.const_qp.intra, rc.const_qp.inter_p), (23, 23));
    assert_eq!(rc.flags, 0, "lookahead and AQ off by default");
    assert_eq!(rc.lookahead_depth, 0);
}

#[test]
fn configures_bitrates() {
    let mut config = preset_config();
    let cbr = Settings {
        rate_control: RateControl::Cbr(6_000_000),
        ..settings()
    };
    configure(&mut config, &cbr);
    let rc = config.rc_params;
    assert_eq!(rc.rate_control_mode, ffi::RC_CBR);
    assert_eq!(
        (rc.average_bit_rate, rc.max_bit_rate),
        (6_000_000, 6_000_000)
    );
    assert_eq!(
        (rc.vbv_buffer_size, rc.vbv_initial_delay),
        (6_000_000, 3_000_000)
    );
    let vbr = Settings {
        rate_control: RateControl::Vbr(6_000_000),
        ..settings()
    };
    configure(&mut config, &vbr);
    let rc = config.rc_params;
    assert_eq!(rc.rate_control_mode, ffi::RC_VBR);
    assert_eq!(
        (rc.average_bit_rate, rc.max_bit_rate),
        (6_000_000, 12_000_000)
    );
    assert_eq!(
        (rc.vbv_buffer_size, rc.vbv_initial_delay),
        (12_000_000, 6_000_000)
    );
}

#[test]
fn configures_lookahead_and_adaptive_quantisation_when_asked() {
    let mut config = EMPTY_CONFIG;
    let s = Settings {
        lookahead: 16,
        adaptive_quantisation: true,
        sample_aspect_ratio: None,
        ..settings()
    };
    configure(&mut config, &s);
    let rc = config.rc_params;
    let wanted = ffi::RC_ENABLE_AQ | ffi::RC_ENABLE_LOOKAHEAD | ffi::RC_DISABLE_IADAPT;
    assert_eq!(rc.flags, wanted);
    assert_eq!(rc.lookahead_depth, 16);
}

#[test]
fn initializes_synchronously_with_the_preset_and_tuning_asked() {
    let mut config = EMPTY_CONFIG;
    let s = Settings {
        preset: 7,
        tuning: Tuning::LowLatency,
        frame_rate: [30_000, 1001],
        ..settings()
    };
    let init = initialize_params(&s, &mut config);
    assert_eq!(init.version, ffi::INITIALIZE_PARAMS_VER);
    assert_eq!(init.encode_guid, ffi::CODEC_H264);
    assert_eq!(init.preset_guid, ffi::PRESETS[6]);
    assert_eq!(init.tuning_info, ffi::TUNING_LOW_LATENCY);
    assert_eq!((init.encode_width, init.encode_height), (1920, 1080));
    assert_eq!((init.frame_rate_num, init.frame_rate_den), (30_000, 1001));
    assert_eq!((init.enable_encode_async, init.enable_ptd), (0, 1));
    assert_eq!(init.encode_config, &raw mut config);
}

#[test]
fn configures_hevc_main10_without_parameter_sets_in_pictures() {
    use crate::ffi::codec as union;
    let mut config = preset_config();
    let preset_flags = union::HEVC_REPEAT_SPSPPS | union::HEVC_OUTPUT_AUD | 1 << 9;
    config.h264.set_word(union::FLAGS_WORD, preset_flags | 1);
    configure_codec(&mut config, &settings(), Codec::Hevc10);
    assert_eq!(config.profile_guid, ffi::HEVC_PROFILE_MAIN10);
    assert_eq!(config.frame_interval_p, 1, "no B pictures");
    // Constrained intra prediction, as the preset had it, kept; 4:2:0, 10 bits.
    let wanted = 1 | union::HEVC_DISABLE_SPSPPS | 1 << 9 | 2 << 11;
    assert_eq!(config.h264.word(union::FLAGS_WORD), wanted);
    assert_eq!(config.h264.word(union::IDR_PERIOD_WORD), 60);
    assert_eq!(config.rc_params.rate_control_mode, ffi::RC_CONSTQP);
    configure_codec(&mut config, &settings(), Codec::Hevc);
    assert_eq!(config.profile_guid, ffi::HEVC_PROFILE_MAIN);
    let wanted = 1 | union::HEVC_DISABLE_SPSPPS | 1 << 9;
    assert_eq!(config.h264.word(union::FLAGS_WORD), wanted);
}

#[test]
fn configures_av1_as_obus_without_sequence_headers_in_pictures() {
    use crate::ffi::codec as union;
    let mut config = preset_config();
    let preset_flags = union::AV1_ANNEX_B | union::AV1_REPEAT_SEQUENCE_HEADER | 1 << 7;
    config.h264.set_word(union::FLAGS_WORD, preset_flags);
    configure_codec(&mut config, &settings(), Codec::Av1_10);
    assert_eq!(config.profile_guid, ffi::AV1_PROFILE_MAIN);
    let wanted = union::AV1_DISABLE_SEQUENCE_HEADER | 1 << 7 | 2 << 12 | 2 << 15;
    assert_eq!(config.h264.word(union::FLAGS_WORD), wanted);
    assert_eq!(config.h264.word(union::IDR_PERIOD_WORD), 60);
    configure_codec(&mut config, &settings(), Codec::Av1);
    let wanted = union::AV1_DISABLE_SEQUENCE_HEADER | 1 << 7;
    assert_eq!(config.h264.word(union::FLAGS_WORD), wanted);
}

#[test]
fn initializes_each_codec_with_its_guid() {
    let mut config = EMPTY_CONFIG;
    for (codec, guid) in [
        (Codec::H264, ffi::CODEC_H264),
        (Codec::Hevc10, ffi::CODEC_HEVC),
        (Codec::Av1, ffi::CODEC_AV1),
    ] {
        let init = initialize_codec_params(&settings(), codec, &mut config);
        assert_eq!(init.encode_guid, guid);
    }
}

#[test]
fn the_display_shape_is_the_pictures_times_the_pixels() {
    let mut config = EMPTY_CONFIG;
    let square = initialize_params(&settings(), &mut config);
    assert_eq!((square.dar_width, square.dar_height), (1920, 1080));
    let s = Settings {
        width: 600,
        height: 480,
        sample_aspect_ratio: Some([64, 45]),
        ..settings()
    };
    let init = initialize_params(&s, &mut config);
    // 16:9.
    assert_eq!(init.dar_width * 9, init.dar_height * 16);
}
