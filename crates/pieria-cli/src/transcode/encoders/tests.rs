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
