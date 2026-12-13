use super::*;

#[test]
fn nvenc_takes_h265_at_8_and_10_bits_and_h264_at_8() {
    use pieria_nvenc::Codec;
    assert_eq!(nvenc_codec(VideoCodec::H264, 8), Some(Codec::H264));
    assert_eq!(nvenc_codec(VideoCodec::H265, 8), Some(Codec::Hevc));
    assert_eq!(nvenc_codec(VideoCodec::H265, 10), Some(Codec::Hevc10));
    assert_eq!(nvenc_codec(VideoCodec::H264, 10), None);
}
