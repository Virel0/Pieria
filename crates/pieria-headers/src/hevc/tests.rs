use super::*;

#[test]
fn refuses_what_isnt_a_sequence_parameter_set() {
    // A video parameter set: type 32.
    assert!(parse_sps(&[0x40, 0x01, 0x0C]).is_err());
    assert!(parse_sps(&[0x42]).is_err(), "no room for the header");
    assert!(parse_sps(&[0x42, 0x01, 0x01]).is_err(), "cut short");
}

#[test]
fn the_conformance_window_counts_chroma_samples() {
    // 1920x1088 4:2:0, four chroma rows (eight lines) off the bottom.
    assert_eq!(conformance(1920, 1088, 1, [0, 0, 0, 4]), Ok((1920, 1080)));
    // 4:2:2: horizontal offsets count two samples, vertical ones one.
    assert_eq!(conformance(64, 48, 2, [1, 1, 2, 2]), Ok((60, 44)));
    assert!(
        conformance(16, 16, 1, [4, 4, 0, 0]).is_err(),
        "nothing left"
    );
}

#[test]
fn a_predicted_set_takes_its_pictures_from_the_one_before() {
    // The reference set: pictures at -1, -3 and +2. Predicting with deltaRps = -1 (sign 1,
    // abs_delta_rps_minus1 0) and every entry kept moves them to -2, -4, +1, and adds -1.
    let reference = vec![(vec![-1, -3], vec![2])];
    // delta_rps_sign 1, abs_delta_rps_minus1 ue(0) = '1', then four used_by_curr_pic flags of 1.
    // Bits: sign 1 | ue(0) 1 | used 1 1 1 1 | padding 00.
    let data = [0b1111_1100_u8];
    let mut r = BitReader::new(&data);
    let (s0, s1) = predicted_set(&mut r, &reference).unwrap();
    assert_eq!((s0, s1), (vec![-1, -2, -4], vec![1]));
    // Keeping nothing: each of the four entries has a used flag of 0 and a use_delta flag of 0.
    // Bits: sign 1 | ue(0) 1 | used 0, use_delta 0, four times.
    let data = [0b1100_0000, 0b0000_0000];
    let mut r = BitReader::new(&data);
    assert_eq!(predicted_set(&mut r, &reference).unwrap(), (vec![], vec![]));
}

#[test]
fn an_explicit_set_counts_out_from_the_current_picture() {
    // Two negatives (deltas 1 and 2: -1, -3), one positive (delta 2: +2), each used.
    // ue(2)='011', ue(1)='010', then ue(0)='1',1, ue(1)='010',1, ue(1)='010',1.
    // Bits: 011 | 010 | 1 1 | 010 1 | 010 1.
    let data = [0b0110_1011, 0b0101_0101, 0];
    let mut r = BitReader::new(&data);
    assert_eq!(explicit_set(&mut r).unwrap(), (vec![-1, -3], vec![2]));
}

#[test]
fn tells_keyframes_by_irap_pictures() {
    // CRA (21), IDR_W_RADL (19) and BLA_W_LP (16) are entry points; TRAIL_R (1) isn't.
    for nal_type in [16u8, 19, 21] {
        assert!(starts_keyframe(&[
            0,
            0,
            1,
            0x46,
            1,
            0,
            0,
            1,
            nal_type << 1,
            1,
            0xAF
        ]));
    }
    assert!(!starts_keyframe(&[
        0,
        0,
        1,
        0x46,
        1,
        0,
        0,
        1,
        1 << 1,
        1,
        0xAF
    ]));
    assert!(!starts_keyframe(&[0, 0, 1, 22 << 1, 1]));
}
