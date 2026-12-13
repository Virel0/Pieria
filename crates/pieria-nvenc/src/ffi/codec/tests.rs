use super::*;
use crate::settings::EMPTY_CONFIG;

#[test]
fn words_cover_the_h264_members_fields_in_order() {
    let mut config = EMPTY_CONFIG.h264;
    for index in 0..320 {
        config.set_word(index, index as u32 + 1);
    }
    assert_eq!((config.flags, config.level, config.idr_period), (1, 2, 3));
    assert_eq!(config.rest[0], 4);
    assert_eq!(config.rest[316], 320);
    assert_eq!(config.word(FLAGS_WORD), 5);
    assert_eq!(config.word(IDR_PERIOD_WORD), 6);
    assert!(config.word_mut(320).is_none());
    assert_eq!(config.word(320), 0);
}

#[test]
fn fields_are_masked_to_their_width() {
    assert_eq!(field(2, HEVC_BIT_DEPTH_SHIFT, 3), (0b111 << 11, 2 << 11));
    assert_eq!(field(9, AV1_CHROMA_FORMAT_SHIFT, 2), (0b11 << 7, 1 << 7));
}
