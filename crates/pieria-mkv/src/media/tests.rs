use super::*;
use crate::testing::{float as f, master, uint as u};

#[test]
fn reads_a_picture_with_its_hdr_colour() {
    let colour = master(
        ids::COLOUR,
        &[
            u(ids::MATRIX_COEFFICIENTS, 9),
            u(ids::BITS_PER_CHANNEL, 10),
            u(ids::RANGE, 1),
            u(ids::TRANSFER_CHARACTERISTICS, 16),
            u(ids::PRIMARIES, 9),
            u(ids::MAX_CLL, 1000),
            u(ids::MAX_FALL, 400),
        ],
    );
    let body = [
        u(ids::PIXEL_WIDTH, 3840),
        u(ids::PIXEL_HEIGHT, 2160),
        u(ids::FLAG_INTERLACED, 2),
        colour,
    ]
    .concat();
    let v = video(&body, 0).unwrap();
    assert_eq!((v.pixel_width, v.pixel_height), (3840, 2160));
    assert_eq!(v.interlacing, Interlacing::Progressive);
    assert_eq!(v.display_width, None);
    assert_eq!(
        v.colour,
        Some(Colour {
            matrix_coefficients: 9,
            bits_per_channel: 10,
            range: 1,
            transfer_characteristics: 16,
            primaries: 9,
            max_cll: Some(1000),
            max_fall: Some(400),
        })
    );
}

#[test]
fn a_colour_element_left_empty_takes_the_specifications_defaults() {
    let body = [
        u(ids::PIXEL_WIDTH, 2),
        u(ids::PIXEL_HEIGHT, 2),
        master(ids::COLOUR, &[]),
    ]
    .concat();
    let c = video(&body, 0).unwrap().colour.unwrap();
    assert_eq!(
        (
            c.matrix_coefficients,
            c.transfer_characteristics,
            c.primaries,
            c.range
        ),
        (2, 2, 2, 0)
    );
}

#[test]
fn a_picture_needs_a_size() {
    assert!(video(&u(ids::PIXEL_WIDTH, 640), 0).is_err());
}

#[test]
fn reads_samples_with_the_specifications_defaults() {
    let body = [f(ids::SAMPLING_FREQUENCY, 48_000.0), u(ids::CHANNELS, 6)].concat();
    let a = audio(&body, 0).unwrap();
    assert_eq!((a.sampling_frequency, a.channels), (48_000.0, 6));
    assert_eq!((a.output_sampling_frequency, a.bit_depth), (None, None));
    let empty = audio(&[], 0).unwrap();
    assert_eq!((empty.sampling_frequency, empty.channels), (8000.0, 1));
    assert!(audio(&u(ids::CHANNELS, 0), 0).is_err());
    assert!(audio(&f(ids::SAMPLING_FREQUENCY, f64::NAN), 0).is_err());
    assert!(audio(&f(ids::OUTPUT_SAMPLING_FREQUENCY, -1.0), 0).is_err());
}
