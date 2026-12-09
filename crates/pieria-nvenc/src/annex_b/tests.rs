use super::*;

const SPS_PPS: &[u8] = &[
    0, 0, 0, 1, 0x67, 0x64, 0, 0x28, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80,
];

#[test]
fn finds_each_nal_units_type_after_three_and_four_byte_start_codes() {
    let data = [
        0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x06, 5, 0, 0, 1, 0x65,
    ];
    assert_eq!(nal_types(&data).unwrap(), [7, 8, 6, 5]);
    assert_eq!(nal_types(&[0, 0, 1, 0x41, 0x9a]).unwrap(), [1]);
}

#[test]
fn refuses_data_that_isnt_a_byte_stream() {
    for data in [
        &[][..],
        &[0x65, 0, 0, 1, 0x65],
        &[0, 0, 1],
        &[0, 0, 1, 0x65, 0, 0, 1],
        &[0, 0, 1, 0x65, 0, 0, 0, 1],
        &[0, 0, 1, 0xe5],
    ] {
        assert!(
            matches!(nal_types(data), Err(Error::Driver(_))),
            "{data:02x?}"
        );
    }
}

#[test]
fn parameter_sets_are_a_sequence_then_a_picture_set() {
    check_parameter_sets(SPS_PPS).unwrap();
    assert!(check_parameter_sets(&SPS_PPS[8..]).is_err(), "PPS alone");
    assert!(check_parameter_sets(&[SPS_PPS, &[0, 0, 1, 0x65, 0x88]].concat()).is_err());
    assert!(check_parameter_sets(&SPS_PPS[..8]).is_err(), "SPS alone");
}

#[test]
fn a_segments_first_picture_is_idr_and_the_rest_are_not() {
    let idr = [
        0, 0, 0, 1, 0x06, 5, 0x80, 0, 0, 1, 0x65, 0x88, 0, 0, 1, 0x65, 0x99,
    ];
    let p = [0, 0, 0, 1, 0x41, 0x9a, 0, 0, 1, 0x41, 0x9b];
    check_picture(&idr, true).unwrap();
    check_picture(&p, false).unwrap();
    assert!(
        check_picture(&idr, false).is_err(),
        "an IDR picture mid-segment"
    );
    assert!(
        check_picture(&p, true).is_err(),
        "a segment starting with a P picture"
    );
    let mixed = [0, 0, 1, 0x65, 0x88, 0, 0, 1, 0x41, 0x9a];
    assert!(check_picture(&mixed, true).is_err());
}

#[test]
fn a_picture_holds_no_parameter_sets_and_at_least_one_slice() {
    let with_sets = [SPS_PPS, &[0, 0, 1, 0x65, 0x88]].concat();
    assert!(check_picture(&with_sets, true).is_err());
    assert!(check_picture(&[0, 0, 1, 0x06, 5, 0x80], true).is_err());
    assert!(check_picture(&[0, 0, 1, 0x09, 0x10, 0, 0, 1, 0x41, 1], false).is_err());
    check_picture(&[0, 0, 1, 0x41, 1, 0, 0, 1, 0x0c, 0xff, 0x80], false).unwrap();
}
