use std::io::Cursor;

use super::*;
use pieria_gpu::encode::Codec;

fn args(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

fn parsed(text: &str) -> Option<Options> {
    options(&args(text))
}

const BASE: &str = "in.yuv out.h264 --width 1920 --height 1080 --fps 30000/1001 --codec h264";

#[test]
fn reads_every_option() {
    let o = parsed(&format!(
        "{BASE} --bitrate 8M --rate-control cbr --quality-level 3 --device 1 --gop 48 \
         --pixel-format yuv420p"
    ))
    .unwrap();
    assert_eq!(
        (o.input.to_str(), o.output.to_str()),
        (Some("in.yuv"), Some("out.h264"))
    );
    assert_eq!(
        o.settings,
        Settings {
            sample_aspect_ratio: None,
            width: 1920,
            height: 1080,
            frame_rate: [30_000, 1001],
            rate_control: RateControl::Cbr(8_000_000),
            quality_level: 3,
            gop: 48,
        }
    );
    assert_eq!((o.device, o.yuv420p), (Some(1), true));
}

#[test]
fn fills_in_the_defaults() {
    let o = parsed(BASE).unwrap();
    assert_eq!(o.settings.rate_control, RateControl::ConstantQp(DEFAULT_QP));
    assert_eq!(o.settings.quality_level, 0);
    assert_eq!(o.settings.gop, 60, "two seconds at 29.97, rounded up");
    assert_eq!((o.device, o.yuv420p), (None, false));
    let vbr = parsed(&format!("{BASE} --bitrate 2500k")).unwrap();
    assert_eq!(vbr.settings.rate_control, RateControl::Vbr(2_500_000));
    let qp = parsed(&format!("{BASE} --qp 18 --fps 25")).unwrap();
    assert_eq!(qp.settings.rate_control, RateControl::ConstantQp(18));
    assert_eq!((qp.settings.frame_rate, qp.settings.gop), ([25, 1], 50));
}

#[test]
fn refuses_what_it_does_not_understand() {
    for bad in [
        "in.yuv out.h264 --width 1920 --height 1080 --fps 30",
        "in.yuv out.h264 --width 1920 --height 1080 --codec h264",
        "in.yuv out.h264 --height 1080 --fps 30 --codec h264",
        "in.yuv --width 1920 --height 1080 --fps 30 --codec h264",
    ] {
        assert_eq!(parsed(bad), None, "{bad}");
    }
    for extra in [
        "--codec vp9",
        "--qp 20 --bitrate 1M",
        "--qp 20 --rate-control cbr",
        "--rate-control vbr",
        "--rate-control abr --bitrate 1M",
        "--bitrate 1G",
        "--bitrate 99999999999999999999M",
        "--fps 30/0",
        "--fps 0",
        "--pixel-format rgb24",
        "--qp 300",
        "--width",
        "--loud yes",
    ] {
        assert_eq!(parsed(&format!("{BASE} {extra}")), None, "{extra}");
    }
}

#[test]
fn converts_yuv420p_to_nv12() {
    // 4x2 luma, then 2x1 Cb and 2x1 Cr.
    let picture = [1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 20, 21];
    let mut out = [0u8; 12];
    yuv420p_to_nv12(&picture, 4, 2, &mut out);
    assert_eq!(out, [1, 2, 3, 4, 5, 6, 7, 8, 10, 20, 11, 21]);
    let mut short = [0u8; 12];
    yuv420p_to_nv12(&picture[..9], 4, 2, &mut short);
    assert_eq!(
        short[..8],
        picture[..8],
        "a short picture converts what's there"
    );
}

#[test]
fn reads_whole_pictures_and_stops_at_the_end() {
    let mut input = Cursor::new(vec![7u8; 10]);
    let mut picture = [0u8; 4];
    assert!(read_picture(&mut input, &mut picture).unwrap());
    assert!(read_picture(&mut input, &mut picture).unwrap());
    let partial = read_picture(&mut input, &mut picture).unwrap_err();
    assert_eq!(partial.kind(), io::ErrorKind::UnexpectedEof);
    assert!(
        !read_picture(&mut input, &mut picture).unwrap(),
        "nothing left"
    );
}

#[test]
fn gives_each_failure_its_exit_status() {
    let code = |e: EncodeError| failure(e).code;
    assert_eq!(
        code(EncodeError::NoVulkan(pieria_gpu::Status::NoLibrary)),
        4
    );
    assert_eq!(code(EncodeError::Unsupported("no".to_owned())), 4);
    assert_eq!(code(EncodeError::Invalid("odd")), 2);
    assert_eq!(code(EncodeError::Input(io::ErrorKind::NotFound)), 3);
    assert_eq!(code(EncodeError::Input(io::ErrorKind::UnexpectedEof)), 5);
    assert_eq!(code(EncodeError::Write(io::ErrorKind::StorageFull)), 1);
    assert_eq!(code(EncodeError::Status(-1)), 5);
    assert_eq!(code(EncodeError::Output("bad")), 5);
    assert_eq!(code(EncodeError::Vulkan("vkCreateDevice", -3)), 5);
    assert_eq!(
        failure(EncodeError::Input(io::ErrorKind::UnexpectedEof)).message,
        "the input ends part way through a picture"
    );
}

#[test]
fn says_why_when_no_gpu_can_encode() {
    // On a machine without Vulkan (CI) the command stops with status 4; with a GPU that encodes
    // H.264 a picture this large is still refused with 4.
    let dir = std::env::temp_dir().join(format!("pieria-gpu-encode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("in.nv12");
    std::fs::write(&input, [0u8; 64]).unwrap();
    let mut command = vec![
        input.into_os_string(),
        dir.join("out.h264").into_os_string(),
    ];
    command.extend(args("--width 16384 --height 16384 --fps 25 --codec h264"));
    let result = run(&command);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(result.map_err(|f| f.code), Err(4));
}

#[test]
fn chooses_the_interface() {
    assert_eq!(parsed(BASE).unwrap().api, Api::Vulkan);
    assert_eq!(
        parsed(&format!("{BASE} --api vaapi")).unwrap().api,
        Api::Vaapi
    );
    assert_eq!(
        parsed(&format!("{BASE} --api vaapi --api vulkan"))
            .unwrap()
            .api,
        Api::Vulkan
    );
    assert_eq!(parsed(&format!("{BASE} --api nvenc")), None);
}

#[test]
fn gives_each_vaapi_failure_its_exit_status() {
    use pieria_vaapi::encode::EncodeError as Va;
    let code = |e: Va| vaapi::failure(e).code;
    assert_eq!(code(Va::NoLibrary), 4);
    assert_eq!(code(Va::Unsupported("no".to_owned())), 4);
    assert_eq!(code(Va::Invalid("odd")), 2);
    assert_eq!(code(Va::Input(io::ErrorKind::NotFound)), 3);
    assert_eq!(code(Va::Input(io::ErrorKind::UnexpectedEof)), 5);
    assert_eq!(code(Va::Write(io::ErrorKind::StorageFull)), 1);
    assert_eq!(code(Va::Va("vaEndPicture", 0x18)), 5);
    assert_eq!(code(Va::Output("bad")), 5);
    assert_eq!(code(Va::Driver("odd")), 5);
}

#[test]
fn says_why_when_no_gpu_can_encode_through_vaapi() {
    // Without libva or a render node (CI) the command stops with status 4; with a driver that
    // encodes H.264 a picture this large is still refused with 4.
    let dir = std::env::temp_dir().join(format!("pieria-vaapi-encode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("in.nv12");
    std::fs::write(&input, [0u8; 64]).unwrap();
    let mut command = vec![
        input.into_os_string(),
        dir.join("out.h264").into_os_string(),
    ];
    command.extend(args(
        "--width 16384 --height 16384 --fps 25 --codec h264 --api vaapi",
    ));
    let result = run(&command);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(result.map_err(|f| f.code), Err(4));
}

#[test]
fn reads_h265_and_p010() {
    let main = parsed(&format!("{BASE} --codec h265")).unwrap();
    assert!(main.h265 && !main.p010);
    let main10 = parsed(&format!("{BASE} --codec h265 --pixel-format p010")).unwrap();
    assert!(main10.h265 && main10.p010 && !main10.yuv420p);
    let back = parsed(&format!(
        "{BASE} --codec h265 --pixel-format p010 --pixel-format nv12"
    ));
    assert!(!back.unwrap().p010);
    assert_eq!(
        parsed(&format!("{BASE} --pixel-format p010")),
        None,
        "H.264 is 8-bit"
    );
}

#[test]
fn reads_av1_at_8_and_10_bits() {
    let eight = parsed(&format!("{BASE} --codec av1")).unwrap();
    assert!(eight.av1 && !eight.h265 && !eight.p010);
    let ten = parsed(&format!("{BASE} --codec av1 --pixel-format p010 --qp 200")).unwrap();
    assert!(ten.av1 && ten.p010);
    assert_eq!(ten.settings.rate_control, RateControl::ConstantQp(200));
    let codec = |flags: &str| vulkan_codec(&parsed(&format!("{BASE} {flags}")).unwrap());
    assert_eq!(codec("--codec av1").ok(), Some(Codec::Av1));
    assert_eq!(
        codec("--codec av1 --pixel-format yuv420p").ok(),
        Some(Codec::Av1)
    );
    assert_eq!(
        codec("--codec av1 --pixel-format p010").ok(),
        Some(Codec::Av1_10)
    );
    let default = parsed(&format!("{BASE} --codec av1")).unwrap();
    assert_eq!(default.settings.rate_control, RateControl::ConstantQp(90));
    assert_eq!(default.settings.gop, 60, "two seconds at 30000/1001");
    let fast = parsed(&BASE.replace("30000/1001", "120").replace("h264", "av1")).unwrap();
    assert_eq!(
        fast.settings.gop, 128,
        "two seconds at 120, held to AV1's most"
    );
    let h264 = parsed(&BASE.replace("30000/1001", "120")).unwrap();
    assert_eq!(h264.settings.gop, 240);
}

#[test]
fn refuses_av1_through_vaapi_before_opening_anything() {
    let mut options = parsed(&format!("{BASE} --codec av1 --api vaapi")).unwrap();
    options.input = OsString::from("/nonexistent/in.yuv");
    assert_eq!(encode(&options).map_err(|f| f.code).err(), Some(4));
}

#[test]
fn chooses_the_vulkan_codec_from_the_options() {
    let codec = |flags: &str| vulkan_codec(&parsed(&format!("{BASE} {flags}")).unwrap());
    assert_eq!(codec("--codec h264").ok(), Some(Codec::H264));
    assert_eq!(
        codec("--codec h264 --pixel-format yuv420p").ok(),
        Some(Codec::H264)
    );
    assert_eq!(codec("--codec h265").ok(), Some(Codec::Hevc));
    assert_eq!(
        codec("--codec h265 --pixel-format p010")
            .map_err(|f| f.code)
            .err(),
        Some(4),
        "Main 10 isn't encoded through Vulkan yet"
    );
}

#[test]
fn opens_the_input_for_h264_and_h265_and_refuses_main_10_first() {
    // H.264 and H.265 open the input before the GPU; Main 10 through Vulkan is refused before
    // either, so no GPU is needed to see it.
    for (flags, code) in [
        ("--codec h264", 3),
        ("--codec h265", 3),
        ("--codec h265 --pixel-format p010", 4),
    ] {
        let mut options = parsed(&format!("{BASE} {flags}")).unwrap();
        options.input = OsString::from("/nonexistent/in.yuv");
        assert_eq!(
            encode(&options).map_err(|f| f.code).err(),
            Some(code),
            "{flags}"
        );
    }
}

#[test]
fn names_levels_as_numbers() {
    use pieria_vaapi::encode::Codec;
    assert_eq!(vaapi::level(Codec::H264, 41), "4.1");
    assert_eq!(vaapi::level(Codec::Hevc, 123), "4.1");
    assert_eq!(vaapi::level(Codec::Hevc10, 150), "5.0");
    assert_eq!(vaapi::level(Codec::Hevc, 63), "2.1");
}
