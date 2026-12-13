use super::*;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

const BASE: [&str; 10] = [
    "in", "out", "--width", "1920", "--height", "1080", "--fps", "30", "--codec", "h264",
];

fn with(extra: &[&str]) -> Option<Options> {
    options(&args(&[&BASE[..], extra].concat()))
}

#[test]
fn reads_gpu_encodes_defaults() {
    let o = with(&[]).unwrap();
    assert_eq!((o.settings.width, o.settings.height), (1920, 1080));
    assert_eq!(o.settings.frame_rate, [30, 1]);
    assert_eq!(o.settings.rate_control, RateControl::ConstantQp(23));
    assert_eq!(o.settings.gop, 60, "two seconds of pictures");
    assert_eq!(
        (o.settings.preset, o.settings.lookahead, o.device),
        (4, 0, 0)
    );
    assert!(!o.yuv420p && !o.settings.adaptive_quantisation && o.frames.is_none());
    let o = with(&["--fps", "30000/1001"]).unwrap();
    assert_eq!(o.settings.gop, 60, "rounded up");
    let o = with(&["--fps", "25"]).unwrap();
    assert_eq!(o.settings.gop, 50);
}

#[test]
fn reads_every_option() {
    let o = with(&[
        "--pixel-format",
        "yuv420p",
        "--gop",
        "48",
        "--bitrate",
        "6M",
        "--device",
        "1",
        "--preset",
        "p7",
        "--tuning",
        "low-latency",
        "--lookahead",
        "16",
        "--aq",
        "--frames",
        "10",
    ])
    .unwrap();
    assert!(o.yuv420p && o.settings.adaptive_quantisation);
    assert_eq!(o.settings.rate_control, RateControl::Vbr(6_000_000));
    assert_eq!(
        (o.settings.gop, o.settings.preset, o.settings.lookahead),
        (48, 7, 16)
    );
    assert_eq!(
        (o.settings.tuning, o.device, o.frames),
        (Tuning::LowLatency, 1, Some(10))
    );
    let cbr = with(&["--bitrate", "2500k", "--rate-control", "cbr"]).unwrap();
    assert_eq!(cbr.settings.rate_control, RateControl::Cbr(2_500_000));
    let vbr = with(&["--rate-control", "vbr", "--bitrate", "800000"]).unwrap();
    assert_eq!(vbr.settings.rate_control, RateControl::Vbr(800_000));
    let qp = with(&["--qp", "30"]).unwrap();
    assert_eq!(qp.settings.rate_control, RateControl::ConstantQp(30));
}

#[test]
fn refuses_options_it_doesnt_understand() {
    for extra in [
        &["--width"][..],
        &["--pixel-format", "rgb24"],
        &["--codec", "hevc"],
        &["--qp", "20", "--bitrate", "6M"],
        &["--rate-control", "cbr"],
        &["--rate-control", "abr", "--bitrate", "6M"],
        &["--bitrate", "6G"],
        &["--quality-level", "1"],
        &["--preset", "7"],
        &["--tuning", "lossless"],
        &["--qp", "-1"],
        &["--fps", "30/0"],
    ] {
        assert!(with(extra).is_none(), "{extra:?}");
    }
    assert!(options(&args(&BASE[..8])).is_none(), "no --codec");
    assert!(
        options(&args(&["in", "out", "--codec", "h264"])).is_none(),
        "no --fps"
    );
}

#[test]
fn reads_whole_pictures_and_refuses_a_cut_one() {
    let mut buffer = [0_u8; 4];
    let mut input: &[u8] = &[1, 2, 3, 4, 5, 6];
    assert!(read_picture(&mut input, &mut buffer).unwrap());
    assert_eq!(buffer, [1, 2, 3, 4]);
    assert_eq!(read_picture(&mut input, &mut buffer).unwrap_err().code, 3);
    let mut empty: &[u8] = &[];
    assert!(!read_picture(&mut empty, &mut buffer).unwrap());
}

#[test]
fn says_why_it_stopped_by_its_status() {
    use pieria_nvenc::Error;
    assert_eq!(refused(&Error::Settings("x")).code, 2);
    assert_eq!(refused(&Error::NoDriver("x")).code, 4);
    assert_eq!(refused(&Error::NoDevice).code, 4);
    assert_eq!(refused(&Error::DriverTooOld { offers: (11, 0) }).code, 4);
    assert_eq!(
        refused(&Error::Nvenc {
            call: "x",
            status: 8
        })
        .code,
        5
    );
    assert_eq!(refused(&Error::Driver("x")).code, 5);
}

#[test]
fn refuses_bad_settings_before_reading_anything() {
    let error = run(&args(&[
        "/path/to/nothing",
        "out",
        "--height",
        "1080",
        "--fps",
        "30",
        "--codec",
        "h264",
    ]))
    .unwrap_err();
    assert_eq!(error.code, 2, "no width");
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn a_cut_input_with_lookahead_stops_with_status_3_after_ending_the_stream() {
    // 20 whole pictures and half of one more: the encoder still holds pictures in its
    // lookahead when the cut is found, and must end the stream before freeing them.
    let dir = std::env::temp_dir().join(format!("pieria-nvenc-cut-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("in.nv12");
    std::fs::write(&input, vec![128_u8; 320 * 240 * 3 / 2 * 41 / 2]).unwrap();
    let output = dir.join("out.h264");
    let result = run(&[
        input.into_os_string(),
        output.into_os_string(),
        OsString::from("--width"),
        OsString::from("320"),
        OsString::from("--height"),
        OsString::from("240"),
        OsString::from("--fps"),
        OsString::from("30"),
        OsString::from("--codec"),
        OsString::from("h264"),
        OsString::from("--lookahead"),
        OsString::from("16"),
    ]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(result.unwrap_err().code, 3);
}

#[test]
fn reads_h265_and_av1_at_8_and_10_bits() {
    let codec = |extra: &[&str]| {
        let mut list = BASE.to_vec();
        list.truncate(8);
        options(&args(&[&list[..], extra].concat())).map(|o| (o.codec, o.yuv420p))
    };
    assert_eq!(codec(&["--codec", "h264"]), Some((Codec::H264, false)));
    assert_eq!(codec(&["--codec", "h265"]), Some((Codec::Hevc, false)));
    assert_eq!(codec(&["--codec", "av1"]), Some((Codec::Av1, false)));
    let p010 = ["--pixel-format", "p010"];
    assert_eq!(
        codec(&[&["--codec", "h265"][..], &p010].concat()),
        Some((Codec::Hevc10, false))
    );
    assert_eq!(
        codec(&[&p010[..], &["--codec", "av1"]].concat()),
        Some((Codec::Av1_10, false))
    );
    assert_eq!(
        codec(&["--codec", "av1", "--pixel-format", "yuv420p"]),
        Some((Codec::Av1, true))
    );
    assert_eq!(codec(&[&["--codec", "h264"][..], &p010].concat()), None);
    assert_eq!(codec(&["--codec", "vp9"]), None);
}

#[test]
fn a_gpu_without_the_codec_is_unavailable() {
    use pieria_nvenc::Error;
    assert_eq!(refused(&Error::NoCodec("x")).code, 4);
}

#[test]
fn encodes_av1_at_an_index_near_qp_23s_quality_by_default() {
    let base = &BASE[..8];
    let av1 = options(&args(&[base, &["--codec", "av1"]].concat())).unwrap();
    assert_eq!(av1.settings.rate_control, RateControl::ConstantQp(90));
    let av1_10 = options(&args(
        &[base, &["--codec", "av1", "--pixel-format", "p010"]].concat(),
    ));
    assert_eq!(
        av1_10.unwrap().settings.rate_control,
        RateControl::ConstantQp(90)
    );
    let hevc = options(&args(&[base, &["--codec", "h265"]].concat())).unwrap();
    assert_eq!(hevc.settings.rate_control, RateControl::ConstantQp(23));
    let asked = options(&args(&[base, &["--codec", "av1", "--qp", "23"]].concat())).unwrap();
    assert_eq!(asked.settings.rate_control, RateControl::ConstantQp(23));
}
