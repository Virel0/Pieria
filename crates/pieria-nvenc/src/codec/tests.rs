use super::*;
use crate::RateControl;
use crate::settings::tests::settings;

#[test]
fn ten_bit_codecs_take_p010_pictures_twice_nv12s_size() {
    let s = settings();
    assert_eq!(Codec::H264.frame_bytes(&s), 1920 * 1080 * 3 / 2);
    assert_eq!(Codec::Av1.frame_bytes(&s), 1920 * 1080 * 3 / 2);
    assert_eq!(Codec::Hevc10.frame_bytes(&s), 1920 * 1080 * 3);
    assert_eq!(Codec::Av1_10.frame_bytes(&s), 1920 * 1080 * 3);
    assert_eq!(
        Codec::Hevc10.buffer_format(),
        ffi::BUFFER_FORMAT_YUV420_10BIT
    );
    assert_eq!(Codec::Hevc.buffer_format(), ffi::BUFFER_FORMAT_NV12);
}

#[test]
fn names_profiles_and_guids_follow_the_codec() {
    let all = [
        Codec::H264,
        Codec::Hevc,
        Codec::Hevc10,
        Codec::Av1,
        Codec::Av1_10,
    ];
    let names: Vec<_> = all
        .iter()
        .map(|c| (c.name(), c.profile(), c.bit_depth()))
        .collect();
    assert_eq!(
        names,
        [
            ("h264", "high", 8),
            ("h265", "main", 8),
            ("h265", "main10", 10),
            ("av1", "main", 8),
            ("av1", "main", 10),
        ]
    );
    assert_eq!(Codec::H264.guid(), ffi::CODEC_H264);
    assert_eq!(Codec::Hevc10.guid(), ffi::CODEC_HEVC);
    assert_eq!(Codec::Av1_10.guid(), ffi::CODEC_AV1);
    assert_eq!(Codec::Hevc10.profile_guid(), ffi::HEVC_PROFILE_MAIN10);
    assert_eq!(Codec::Av1_10.profile_guid(), ffi::AV1_PROFILE_MAIN);
}

#[test]
fn hevc_and_av1_pictures_are_bounded_by_twice_the_8_bit_picture() {
    let s = settings();
    let limits = Limits::default();
    let h264 = Codec::H264.max_picture_bytes(&s, &limits).unwrap();
    assert_eq!(h264, s.max_picture_bytes(&limits).unwrap());
    let hevc = Codec::Hevc10.max_picture_bytes(&s, &limits).unwrap();
    assert_eq!(hevc, 1920 * 1080 * 3 + 65_536);
    let big = Settings {
        width: 8192,
        height: 8192,
        ..s
    };
    assert!(
        Codec::Av1.max_picture_bytes(&big, &limits).is_err(),
        "past 64 MiB"
    );
}

#[test]
fn av1_takes_its_whole_quantiser_range_and_h265_its_own() {
    let s = Settings {
        rate_control: RateControl::ConstantQp(255),
        width: 8192,
        height: 4320,
        ..settings()
    };
    s.check_for(Codec::Av1).unwrap();
    s.check_for(Codec::Av1_10).unwrap();
    assert!(s.check_for(Codec::Hevc).is_err(), "QP past 51");
    let hevc = Settings {
        rate_control: RateControl::ConstantQp(51),
        ..s
    };
    hevc.check_for(Codec::Hevc10).unwrap();
    assert!(
        hevc.check_for(Codec::H264).is_err(),
        "8,192 past H.264's 4,096"
    );
}

#[test]
fn refuses_sizes_outside_what_the_gpu_answered() {
    let s = settings();
    // H.265 on a GPU taking 129x33 to 8,192x8,192.
    let answered = [129, 8192, 33, 8192];
    check_sizes(&s, answered).unwrap();
    let outside = Err(Error::Settings(
        "a picture size outside what this GPU's NVENC encodes in the codec",
    ));
    for (width, height) in [(2, 2), (128, 1080), (1920, 32), (8194, 1080), (1920, 8194)] {
        let small = Settings { width, height, ..s };
        assert_eq!(check_sizes(&small, answered), outside, "{width}x{height}");
    }
    let nonsense = Err(Error::Driver("picture sizes no encoder could have"));
    assert_eq!(check_sizes(&s, [0, 8192, 33, 8192]), nonsense);
    assert_eq!(check_sizes(&s, [129, 128, 33, 8192]), nonsense);
    assert_eq!(check_sizes(&s, [129, 8192, -1, 8192]), nonsense);
}
