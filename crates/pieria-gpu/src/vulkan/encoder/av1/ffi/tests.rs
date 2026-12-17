use super::*;

#[test]
fn rate_control_names_a_regular_group_and_no_reference_pattern() {
    // Each predicted frame reads the key frame, which neither pattern the extension names (the
    // flat one, each frame reading the one before, at bit 0x4; the dyadic one at 0x8)
    // describes, nor does a temporal layer pattern (0x2).
    let info = RateControlInfo::regular(60);
    assert_eq!(info.flags, RATE_CONTROL_REGULAR_GOP);
    assert_eq!(info.flags & (0x2 | 0x4 | 0x8), 0);
    assert_eq!((info.gop_frame_count, info.key_frame_period), (60, 60));
    assert_eq!(info.consecutive_bipredictive_frame_count, 0);
    assert_eq!(info.temporal_layer_count, 1);
}
