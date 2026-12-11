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
            chroma_subsampling_horz: None,
            chroma_subsampling_vert: None,
            cb_subsampling_horz: None,
            cb_subsampling_vert: None,
            chroma_siting_horz: 0,
            chroma_siting_vert: 0,
            mastering: None,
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

#[test]
fn reads_every_colour_element_with_the_mastering_display_stereo_mode_and_projection() {
    let mastering = master(
        ids::MASTERING_METADATA,
        &[
            f(ids::PRIMARY_R_CHROMATICITY_X, 0.68),
            f(ids::PRIMARY_R_CHROMATICITY_Y, 0.32),
            f(ids::PRIMARY_G_CHROMATICITY_X, 0.265),
            f(ids::PRIMARY_G_CHROMATICITY_Y, 0.69),
            f(ids::PRIMARY_B_CHROMATICITY_X, 0.15),
            f(ids::PRIMARY_B_CHROMATICITY_Y, 0.06),
            f(ids::WHITE_POINT_CHROMATICITY_X, 0.3127),
            // A four-byte float, as some muxers write.
            crate::testing::el(ids::WHITE_POINT_CHROMATICITY_Y, &0.329f32.to_be_bytes()),
            f(ids::LUMINANCE_MAX, 1000.0),
            f(ids::LUMINANCE_MIN, 0.0001),
        ],
    );
    let colour = master(
        ids::COLOUR,
        &[
            u(ids::CHROMA_SUBSAMPLING_HORZ, 1),
            u(ids::CHROMA_SUBSAMPLING_VERT, 1),
            u(ids::CB_SUBSAMPLING_HORZ, 0),
            u(ids::CB_SUBSAMPLING_VERT, 0),
            u(ids::CHROMA_SITING_HORZ, 1),
            u(ids::CHROMA_SITING_VERT, 2),
            u(ids::TRANSFER_CHARACTERISTICS, 16),
            mastering,
        ],
    );
    let projection = master(
        ids::PROJECTION,
        &[
            u(ids::PROJECTION_TYPE, 1),
            crate::testing::el(ids::PROJECTION_PRIVATE, &[0, 0, 0, 0, 9]),
            f(ids::PROJECTION_POSE_YAW, 90.0),
            f(ids::PROJECTION_POSE_PITCH, -45.5),
            f(ids::PROJECTION_POSE_ROLL, 180.0),
        ],
    );
    let body = [
        u(ids::PIXEL_WIDTH, 64),
        u(ids::PIXEL_HEIGHT, 48),
        u(ids::STEREO_MODE, 3),
        colour,
        projection,
    ]
    .concat();
    let v = video(&body, 0).unwrap();
    assert_eq!(v.stereo_mode, 3);
    let c = v.colour.unwrap();
    assert_eq!(
        (
            c.chroma_subsampling_horz,
            c.chroma_subsampling_vert,
            c.cb_subsampling_horz,
            c.cb_subsampling_vert
        ),
        (Some(1), Some(1), Some(0), Some(0))
    );
    assert_eq!((c.chroma_siting_horz, c.chroma_siting_vert), (1, 2));
    assert_eq!((c.matrix_coefficients, c.transfer_characteristics), (2, 16));
    assert_eq!(
        c.mastering,
        Some(Mastering {
            red_x: Some(0.68),
            red_y: Some(0.32),
            green_x: Some(0.265),
            green_y: Some(0.69),
            blue_x: Some(0.15),
            blue_y: Some(0.06),
            white_x: Some(0.3127),
            white_y: Some(f64::from(0.329f32)),
            luminance_max: Some(1000.0),
            luminance_min: Some(0.0001),
        })
    );
    assert_eq!(
        v.projection,
        Some(Projection {
            kind: 1,
            private: vec![0, 0, 0, 0, 9],
            yaw: 90.0,
            pitch: -45.5,
            roll: 180.0,
        })
    );
}

#[test]
fn a_picture_without_them_has_no_mastering_display_stereo_or_projection() {
    let body = [
        u(ids::PIXEL_WIDTH, 2),
        u(ids::PIXEL_HEIGHT, 2),
        master(ids::COLOUR, &[master(ids::MASTERING_METADATA, &[])]),
        master(ids::PROJECTION, &[]),
    ]
    .concat();
    let v = video(&body, 0).unwrap();
    assert_eq!(v.stereo_mode, 0);
    let c = v.colour.unwrap();
    assert_eq!((c.chroma_siting_horz, c.chroma_siting_vert), (0, 0));
    assert_eq!(c.chroma_subsampling_horz, None);
    // Present but empty: each value is left unknown, and the projection takes the defaults.
    assert_eq!(c.mastering, Some(Mastering::default()));
    let p = v.projection.unwrap();
    assert_eq!((p.kind, p.yaw, p.pitch, p.roll), (0, 0.0, 0.0, 0.0));
    assert!(p.private.is_empty());
    let plain = [u(ids::PIXEL_WIDTH, 2), u(ids::PIXEL_HEIGHT, 2)].concat();
    let v = video(&plain, 0).unwrap();
    assert_eq!((v.colour, v.projection), (None, None));
}

#[test]
fn a_malformed_or_out_of_range_value_is_dropped_and_the_picture_still_reads() {
    let picture = |more: Vec<u8>| [u(ids::PIXEL_WIDTH, 2), u(ids::PIXEL_HEIGHT, 2), more].concat();
    let el = crate::testing::el;
    let mastering = master(
        ids::MASTERING_METADATA,
        &[
            f(ids::PRIMARY_R_CHROMATICITY_X, 1.5),
            f(ids::PRIMARY_R_CHROMATICITY_Y, -0.1),
            f(ids::PRIMARY_G_CHROMATICITY_X, f64::NAN),
            el(ids::PRIMARY_G_CHROMATICITY_Y, &[0x3F, 0x00, 0x00]),
            f(ids::PRIMARY_B_CHROMATICITY_X, 0.0),
            f(ids::PRIMARY_B_CHROMATICITY_Y, 1.0),
            f(ids::LUMINANCE_MAX, f64::INFINITY),
            f(ids::LUMINANCE_MIN, -1.0),
            f(ids::WHITE_POINT_CHROMATICITY_X, 0.3127),
        ],
    );
    let colour = master(
        ids::COLOUR,
        &[
            el(ids::CHROMA_SITING_HORZ, &[0; 9]),
            el(ids::CHROMA_SUBSAMPLING_VERT, &[0; 9]),
            u(ids::CHROMA_SITING_VERT, 2),
            u(ids::PRIMARIES, 9),
            mastering,
        ],
    );
    let v = video(
        &picture([colour, el(ids::STEREO_MODE, &[0; 9])].concat()),
        0,
    )
    .unwrap();
    assert_eq!(v.stereo_mode, 0);
    let c = v.colour.unwrap();
    assert_eq!((c.chroma_siting_horz, c.chroma_siting_vert), (0, 2));
    assert_eq!((c.chroma_subsampling_vert, c.primaries), (None, 9));
    assert_eq!(
        c.mastering,
        Some(Mastering {
            blue_x: Some(0.0),
            blue_y: Some(1.0),
            white_x: Some(0.3127),
            ..Mastering::default()
        })
    );
    // Mastering metadata whose children are cut short is dropped whole.
    let cut = master(
        ids::COLOUR,
        &[el(ids::MASTERING_METADATA, &[0x55, 0xD9, 0x88])],
    );
    assert_eq!(
        video(&picture(cut), 0).unwrap().colour.unwrap().mastering,
        None
    );
    // So is a projection with any part malformed or a rotation out of range.
    for broken in [
        el(ids::PROJECTION, &[0xFF]),
        master(ids::PROJECTION, &[el(ids::PROJECTION_TYPE, &[0; 9])]),
        master(ids::PROJECTION, &[el(ids::PROJECTION_POSE_YAW, &[0, 0])]),
        master(ids::PROJECTION, &[f(ids::PROJECTION_POSE_YAW, 180.5)]),
        master(ids::PROJECTION, &[f(ids::PROJECTION_POSE_PITCH, -90.5)]),
        master(ids::PROJECTION, &[f(ids::PROJECTION_POSE_ROLL, f64::NAN)]),
    ] {
        assert_eq!(video(&picture(broken), 0).unwrap().projection, None);
    }
    let edges = master(
        ids::PROJECTION,
        &[
            f(ids::PROJECTION_POSE_YAW, -180.0),
            f(ids::PROJECTION_POSE_PITCH, 90.0),
            f(ids::PROJECTION_POSE_ROLL, 180.0),
        ],
    );
    let p = video(&picture(edges), 0).unwrap().projection.unwrap();
    assert_eq!((p.yaw, p.pitch, p.roll), (-180.0, 90.0, 180.0));
}
