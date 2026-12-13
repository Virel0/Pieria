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

const HEVC_MAIN: &[u8] = include_bytes!("../../tests/files/hevc-main-64x48.h265");
const HEVC_MAIN10: &[u8] = include_bytes!("../../tests/files/hevc-main10-64x48.h265");

/// A stream's parameter sets, its IDR picture and its P picture, split at the start codes
/// before NAL units 3 and 4 (VPS, SPS, PPS, IDR, P).
fn hevc_parts(stream: &[u8]) -> (&[u8], &[u8], &[u8]) {
    let starts: Vec<usize> = stream
        .windows(3)
        .enumerate()
        .filter(|(_, w)| *w == [0, 0, 1])
        .map(|(i, _)| {
            if i > 0 && stream[i - 1] == 0 {
                i - 1
            } else {
                i
            }
        })
        .collect();
    let (sets, rest) = stream.split_at(starts[3]);
    let (idr, p) = rest.split_at(starts[4] - starts[3]);
    (sets, idr, p)
}

fn hevc_settings() -> Settings {
    Settings {
        width: 64,
        height: 48,
        ..crate::settings::tests::settings()
    }
}

#[test]
fn hevc_parameter_sets_describe_the_profile_depth_and_size_asked() {
    let s = hevc_settings();
    let (main, _, _) = hevc_parts(HEVC_MAIN);
    let (main10, _, _) = hevc_parts(HEVC_MAIN10);
    check_hevc_parameter_sets(main, Codec::Hevc, &s).unwrap();
    check_hevc_parameter_sets(main10, Codec::Hevc10, &s).unwrap();
    let other = Err(Error::Driver("an SPS for another profile, format or size"));
    assert_eq!(check_hevc_parameter_sets(main, Codec::Hevc10, &s), other);
    assert_eq!(check_hevc_parameter_sets(main10, Codec::Hevc, &s), other);
    let wider = Settings { width: 80, ..s };
    assert_eq!(check_hevc_parameter_sets(main, Codec::Hevc, &wider), other);
}

#[test]
fn hevc_parameter_sets_are_a_vps_then_an_sps_and_a_pps_alone() {
    let s = hevc_settings();
    let (sets, idr, _) = hevc_parts(HEVC_MAIN);
    let wrong = Err(Error::Driver(
        "parameter sets other than a VPS, then an SPS and a PPS",
    ));
    let with_picture = [sets, idr].concat();
    assert_eq!(
        check_hevc_parameter_sets(&with_picture, Codec::Hevc, &s),
        wrong
    );
    // From the SPS on, without the VPS.
    let sps_at = sets.windows(4).rposition(|w| w == [0, 0, 1, 0x42]).unwrap() - 1;
    assert_eq!(
        check_hevc_parameter_sets(&sets[sps_at..], Codec::Hevc, &s),
        wrong
    );
    assert!(check_hevc_parameter_sets(&[0, 0, 1, 0x40], Codec::Hevc, &s).is_err());
}

#[test]
fn an_hevc_segments_first_picture_is_idr_and_the_rest_trail() {
    let (_, idr, p) = hevc_parts(HEVC_MAIN);
    check_hevc_picture(idr, true).unwrap();
    check_hevc_picture(p, false).unwrap();
    assert_eq!(
        check_hevc_picture(idr, false),
        Err(Error::Driver("an IDR picture inside a segment"))
    );
    assert_eq!(
        check_hevc_picture(p, true),
        Err(Error::Driver(
            "a segment that doesn't start with an IDR picture"
        ))
    );
    let sei = [0, 0, 1, 0x4e, 0x01, 0x05, 0x80];
    check_hevc_picture(&[&sei[..], p].concat(), false).unwrap();
    let (sets, _, _) = hevc_parts(HEVC_MAIN);
    assert!(check_hevc_picture(&[sets, idr].concat(), true).is_err());
    assert!(check_hevc_picture(&sei, false).is_err(), "no slices");
    let cra = [0, 0, 1, 0x2a, 0x01, 0xaf];
    assert!(check_hevc_picture(&cra, false).is_err());
    assert!(
        check_hevc_picture(&[0, 0, 1, 0x02], false).is_err(),
        "half a header"
    );
}
