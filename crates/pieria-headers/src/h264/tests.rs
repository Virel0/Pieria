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

/// A 1920x1088 Main profile sequence parameter set, level 4.0, cropped to 1080 lines, with
/// `sps_id`, `log2_max_frame_num_minus4`, `log2_max_poc_lsb_minus4` and `max_num_ref_frames`
/// as given.
fn main_1080p(sps_id: u64, frame_num: u64, poc_lsb: u64, refs: u64) -> Vec<u8> {
    use crate::test_bits::{nal, ue};
    let mut f = vec![(77, 8), (0x40, 8), (40, 8), ue(sps_id), ue(frame_num)];
    f.extend([ue(0), ue(poc_lsb), ue(refs), (0, 1), ue(119), ue(67)]);
    f.extend([(1, 1), (1, 1), (1, 1), ue(0), ue(0), ue(0), ue(4), (0, 1)]);
    nal(0x67, &f)
}

#[test]
fn probes_what_it_can_of_values_a_decoder_refuses() {
    let limits = Limits::default();
    let fine = parse_sps(&main_1080p(0, 0, 2, 4)).unwrap();
    assert_eq!((fine.profile_idc, fine.level_idc), (77, 40));
    assert_eq!(
        (fine.width, fine.height, fine.frames_only),
        (1920, 1080, true)
    );
    // A parameter set ID of 32, a 17-bit frame number, a 17-bit order count, 17 references.
    for unit in [
        main_1080p(32, 0, 2, 4),
        main_1080p(0, 13, 2, 4),
        main_1080p(0, 0, 13, 4),
        main_1080p(0, 0, 2, 17),
    ] {
        assert!(parse_sequence(&unit, &limits).is_err());
        let s = parse_sps(&unit).unwrap();
        assert_eq!(
            (s.profile_idc, s.level_idc, s.width, s.height),
            (77, 40, 1920, 1080)
        );
    }
    assert_eq!(parse_sps(&main_1080p(32, 0, 2, 4)).unwrap().id, 32);
}

#[test]
fn no_frames_are_held_back_where_the_set_says_so_without_a_restriction() {
    use crate::test_bits::{nal, ue};
    // 64x48, no VUI: a profile, its constraint flags, the order count's fields.
    let set = |profile: u64, flags: u64, order: &[(u64, u32)]| {
        let mut f = vec![(profile, 8), (flags, 8), (10, 8), ue(0)];
        if profile >= 100 {
            f.extend([ue(1), ue(0), ue(0), (0, 1), (0, 1)]);
        }
        f.push(ue(0));
        f.extend(order);
        f.extend([ue(1), (0, 1), ue(3), ue(2), (1, 1), (1, 1), (0, 1), (0, 1)]);
        let s = parse_sps(&nal(0x67, &f)).unwrap();
        assert_eq!((s.width, s.height), (64, 48));
        s.max_num_reorder_frames
    };
    let lsb = [ue(0), ue(2)];
    assert_eq!(set(77, 0, &lsb), None);
    assert_eq!(set(77, 0, &[ue(2)]), Some(0), "output in decoding order");
    assert_eq!(set(100, 0, &lsb), None);
    assert_eq!(set(100, 0x10, &lsb), Some(0), "High 4:2:0 Intra");
    assert_eq!(set(77, 0x10, &lsb), None, "the flag is level 1b's here");
}
