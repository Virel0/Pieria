use super::*;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn reads_the_defaults_and_every_option() {
    let o = options(&args(&["in", "out", "--width", "1920", "--height", "1080"])).unwrap();
    assert_eq!((o.settings.width, o.settings.height), (1920, 1080));
    assert_eq!(o.settings.rate_control, RateControl::ConstantQp(23));
    assert_eq!(
        (o.settings.gop, o.settings.preset, o.settings.lookahead),
        (60, 4, 0)
    );
    assert_eq!(o.settings.frame_rate, [30, 1]);
    assert!(!o.planar && !o.settings.adaptive_quantisation && o.frames.is_none());
    let o = options(&args(&[
        "in",
        "out",
        "--width",
        "64",
        "--height",
        "48",
        "--format",
        "yuv420p",
        "--fps",
        "30000/1001",
        "--gop",
        "48",
        "--vbr",
        "6000",
        "--preset",
        "p7",
        "--tuning",
        "low-latency",
        "--lookahead",
        "16",
        "--aq",
        "--frames",
        "10",
    ]))
    .unwrap();
    assert!(o.planar && o.settings.adaptive_quantisation);
    assert_eq!(o.settings.frame_rate, [30_000, 1001]);
    assert_eq!(o.settings.rate_control, RateControl::Vbr(6_000_000));
    assert_eq!(
        (o.settings.gop, o.settings.preset, o.settings.lookahead),
        (48, 7, 16)
    );
    assert_eq!(o.settings.tuning, Tuning::LowLatency);
    assert_eq!(o.frames, Some(10));
    let cbr = options(&args(&["i", "o", "--cbr", "2500"])).unwrap();
    assert_eq!(cbr.settings.rate_control, RateControl::Cbr(2_500_000));
}

#[test]
fn refuses_options_it_doesnt_understand() {
    for list in [
        &["in"][..],
        &["in", "out", "--width"],
        &["in", "out", "--format", "rgb24"],
        &["in", "out", "--preset", "7"],
        &["in", "out", "--tuning", "lossless"],
        &["in", "out", "--qp", "-1"],
        &["in", "out", "--fps", "30/"],
        &["in", "out", "--speed", "1"],
    ] {
        assert!(options(&args(list)).is_none(), "{list:?}");
    }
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
    let error = run(&args(&["/path/to/nothing", "out", "--height", "1080"])).unwrap_err();
    assert_eq!(error.code, 2, "no width");
}
