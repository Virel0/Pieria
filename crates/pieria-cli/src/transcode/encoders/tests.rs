use super::*;

#[test]
fn vulkan_takes_h264_at_8_bits_and_av1_at_8_or_10() {
    use pieria_gpu::encode::Codec;
    let codec = |c, depth| vulkan_codec(c, depth).map_err(|f| f.code);
    assert_eq!(codec(VideoCodec::H264, 8), Ok(Codec::H264));
    assert_eq!(codec(VideoCodec::Av1, 8), Ok(Codec::Av1));
    assert_eq!(codec(VideoCodec::Av1, 10), Ok(Codec::Av1_10));
    assert_eq!(codec(VideoCodec::H265, 8), Err(4));
    assert_eq!(codec(VideoCodec::H264, 10), Err(4));
}

#[test]
fn nvenc_takes_h265_at_8_and_10_bits_and_h264_at_8() {
    use pieria_nvenc::Codec;
    assert_eq!(nvenc_codec(VideoCodec::H264, 8), Some(Codec::H264));
    assert_eq!(nvenc_codec(VideoCodec::H265, 8), Some(Codec::Hevc));
    assert_eq!(nvenc_codec(VideoCodec::H265, 10), Some(Codec::Hevc10));
    assert_eq!(nvenc_codec(VideoCodec::H264, 10), None);
}

#[test]
fn av1_at_1080p30_by_default_claims_level_4_and_keeps_its_bitrate() {
    use pieria_gpu::encode::av1;
    let args: Vec<std::ffi::OsString> =
        "in.mkv out --video 0 --codec av1 --encoder vulkan --format mp4"
            .split_whitespace()
            .map(Into::into)
            .collect();
    let o = super::super::options::options(&args).unwrap();
    let shape = Shape {
        size: [1920, 1080],
        depth: 8,
        frame_rate: [30, 1],
        gop: 60,
        aspect: None,
    };
    // VBR, not a constant quantizer, which bounds no bitrate.
    let rate = rate_control(&o.encoder, &shape);
    assert_eq!(rate, RateControl::Vbr(3_000_000));
    // The plan's VBR peak is twice the bitrate; its level is 4.0, within 5.1 and within the
    // level of the picture's size and rate alone, and its MainMbps holds that peak.
    let level = av1::level(shape.size, shape.frame_rate, Some(6_000_000), 23).unwrap();
    assert_eq!(level.idc, 8, "4.0");
    let sized = av1::level(shape.size, shape.frame_rate, None, 23).unwrap();
    assert!(level.idc <= 13 && level.idc == sized.idc);
    let limits = av1::LEVELS.iter().find(|l| l.seq_level_idx == level.idc);
    assert!(limits.is_some_and(|l| l.main_kbps * 1_000 >= 6_000_000));
}
