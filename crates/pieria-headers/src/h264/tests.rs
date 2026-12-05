use super::*;

#[test]
fn refuses_what_isnt_a_sequence_parameter_set() {
    assert!(parse_sps(&[0x68, 0xCE]).is_err(), "a picture parameter set");
    assert!(parse_sps(&[]).is_err());
    assert!(parse_sps(&[0x67, 100]).is_err(), "cut short");
}

#[test]
fn crops_by_the_units_chroma_and_fields_call_for() {
    // 1920x1088 coded, eight lines cropped at the bottom: 4 units of 2 lines in 4:2:0.
    assert_eq!(size(120, 68, true, 1, [0, 0, 0, 4]), Ok((1920, 1080)));
    // Interlaced 4:2:0: a crop unit is 4 lines.
    assert_eq!(size(45, 17, false, 1, [0, 0, 0, 2]), Ok((720, 536)));
    // Monochrome: crop units of one sample.
    assert_eq!(size(4, 3, true, 0, [1, 1, 0, 0]), Ok((62, 48)));
    assert!(size(1, 1, true, 1, [8, 0, 0, 0]).is_err(), "nothing left");
}

#[test]
fn tells_keyframes_by_idr_slices_and_recovery_points() {
    // An IDR slice.
    assert!(starts_keyframe(&[0, 0, 1, 0x65, 0x88, 0x84]));
    // A recovery point SEI after a picture timing one, before a slice that isn't IDR.
    assert!(starts_keyframe(&[
        0, 0, 0, 1, 0x09, 0x10, 0, 0, 1, 0x06, 0x01, 0x02, 0xAA, 0xBB, 0x06, 0x01, 0x84, 0x80, 0,
        0, 1, 0x41, 0x9A
    ]));
    // An access unit delimiter, an SEI without a recovery point, and a non-IDR slice.
    assert!(!starts_keyframe(&[
        0, 0, 0, 1, 0x09, 0x30, 0, 0, 1, 0x06, 0x01, 0x02, 0xAA, 0xBB, 0x80, 0, 0, 1, 0x41, 0x9A
    ]));
    // An SEI cut short.
    assert!(!starts_keyframe(&[0, 0, 1, 0x06, 0xFF, 0xFF]));
    assert!(!starts_keyframe(&[]));
}
