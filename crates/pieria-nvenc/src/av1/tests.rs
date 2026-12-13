use pieria_headers::av1::{kind, obus, temporal_units};

use super::*;
use crate::settings::tests::settings;

const EIGHT_BIT: &[u8] = include_bytes!("../../tests/files/av1-ipp-8-64x64.obu");
const TEN_BIT: &[u8] = include_bytes!("../../tests/files/av1-ipp-10-64x64.obu");

/// The stream's sequence header OBU, and each temporal unit's other OBUs, as NVENC hands them
/// over: no temporal delimiter, no sequence header.
fn as_driver_gives(stream: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut header = Vec::new();
    let mut pictures = Vec::new();
    for unit in temporal_units(stream, &Limits::default()).unwrap() {
        let mut picture = Vec::new();
        for obu in obus(unit).unwrap() {
            let bytes = &unit[obu.offset..obu.payload_offset + obu.payload.len()];
            match obu.obu_type {
                kind::SEQUENCE_HEADER => header = bytes.to_vec(),
                kind::TEMPORAL_DELIMITER => {}
                _ => picture.extend_from_slice(bytes),
            }
        }
        pictures.push(picture);
    }
    (header, pictures)
}

fn small() -> Settings {
    Settings {
        width: 64,
        height: 64,
        ..settings()
    }
}

#[test]
fn takes_a_sequence_header_for_the_codec_and_size_asked() {
    let limits = Limits::default();
    let (header, _) = as_driver_gives(EIGHT_BIT);
    let checked = check_sequence_header(&header, Codec::Av1, &small(), &limits).unwrap();
    assert_eq!(checked, header);
    let after_delimiter = [&TEMPORAL_DELIMITER[..], &header].concat();
    let checked = check_sequence_header(&after_delimiter, Codec::Av1, &small(), &limits);
    assert_eq!(checked.unwrap(), header, "the delimiter is left out");
    let (ten, _) = as_driver_gives(TEN_BIT);
    check_sequence_header(&ten, Codec::Av1_10, &small(), &limits).unwrap();
}

#[test]
fn refuses_a_sequence_header_for_another_depth_or_a_larger_picture() {
    let limits = Limits::default();
    let (header, pictures) = as_driver_gives(EIGHT_BIT);
    let wrong = Err(Error::Driver(
        "a sequence header for another profile, format or size",
    ));
    assert_eq!(
        check_sequence_header(&header, Codec::Av1_10, &small(), &limits),
        wrong
    );
    let larger = Settings {
        width: 66,
        ..small()
    };
    assert_eq!(
        check_sequence_header(&header, Codec::Av1, &larger, &limits),
        wrong
    );
    let other = Err(Error::Driver("a sequence header other than one OBU"));
    let twice = [&header[..], &header].concat();
    assert_eq!(
        check_sequence_header(&twice, Codec::Av1, &small(), &limits),
        other
    );
    let frame = &pictures[0];
    assert_eq!(
        check_sequence_header(frame, Codec::Av1, &small(), &limits),
        other
    );
    assert!(check_sequence_header(&[], Codec::Av1, &small(), &limits).is_err());
}

#[test]
fn writes_each_picture_as_a_temporal_unit_with_the_header_before_key_frames() {
    let (header, pictures) = as_driver_gives(EIGHT_BIT);
    let mut units = Units::new(&small(), &Limits::default());
    let mut out = Vec::new();
    for (n, picture) in pictures.iter().enumerate() {
        units.push(&header, picture, n % 2 == 0, &mut out).unwrap();
    }
    let expected: Vec<u8> = pictures
        .iter()
        .enumerate()
        .flat_map(|(n, picture)| {
            let header = if n % 2 == 0 { &header[..] } else { &[] };
            [&TEMPORAL_DELIMITER[..], header, picture].concat()
        })
        .collect();
    assert_eq!(out, expected);
    let units = temporal_units(&out, &Limits::default()).unwrap();
    assert_eq!(units.len(), 4);
}

#[test]
fn leaves_out_the_drivers_own_temporal_delimiters() {
    let (header, pictures) = as_driver_gives(TEN_BIT);
    let small = small();
    let mut units = Units::new(&small, &Limits::default());
    let mut out = Vec::new();
    let with_delimiter = [&TEMPORAL_DELIMITER[..], &pictures[0]].concat();
    units
        .push(&header, &with_delimiter, true, &mut out)
        .unwrap();
    assert_eq!(
        out,
        [&TEMPORAL_DELIMITER[..], &header, &pictures[0]].concat()
    );
}

#[test]
fn refuses_pictures_out_of_their_place_in_the_segment() {
    let (header, pictures) = as_driver_gives(EIGHT_BIT);
    let limits = Limits::default();
    let mut out = Vec::new();
    let mut units = Units::new(&small(), &limits);
    assert_eq!(
        units.push(&header, &pictures[1], true, &mut out),
        Err(Error::Driver(
            "a segment that doesn't start with a key frame"
        ))
    );
    let mut units = Units::new(&small(), &limits);
    units.push(&header, &pictures[0], true, &mut out).unwrap();
    assert_eq!(
        units.push(&header, &pictures[2], false, &mut out),
        Err(Error::Driver("an intra frame inside a segment"))
    );
    let mut units = Units::new(&small(), &limits);
    assert!(
        units.push(&header, &pictures[1], false, &mut out).is_err(),
        "an inter frame with nothing before it"
    );
}

#[test]
fn refuses_a_frame_of_another_size_or_obus_that_dont_belong() {
    let (header, pictures) = as_driver_gives(EIGHT_BIT);
    let limits = Limits::default();
    let mut out = Vec::new();
    let larger = Settings {
        width: 128,
        ..small()
    };
    let mut units = Units::new(&larger, &limits);
    assert_eq!(
        units.push(&header, &pictures[0], true, &mut out),
        Err(Error::Driver("a frame of another size"))
    );
    let mut units = Units::new(&small(), &limits);
    let with_header = [&header[..], &pictures[0]].concat();
    assert!(units.push(&header, &with_header, true, &mut out).is_err());
    let unsized_obu = [0x30, 0x00];
    assert_eq!(
        units.push(&header, &unsized_obu, true, &mut out),
        Err(Error::Driver("an OBU without its size"))
    );
    assert!(units.push(&header, &[0xff], true, &mut out).is_err());
}
