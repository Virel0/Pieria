//! Pictures put out with 10 bits a sample.

use super::*;

fn deep(settings: &Settings, picture: &[u8]) -> Vec<u16> {
    let mut out = vec![7; 3];
    let mut scaler = Scaler::deep(settings, &Limits::default()).unwrap();
    assert!(!scaler.set_planes(true));
    scaler.picture(picture, &mut out).unwrap();
    values(&out)
}

/// P010's samples, whose low bits are clear.
fn values(bytes: &[u8]) -> Vec<u16> {
    let samples = bytes.as_chunks::<2>().0.iter();
    let each = samples.map(|&s| u16::from_le_bytes(s));
    each.inspect(|s| assert_eq!(s & 63, 0))
        .map(|s| s >> 6)
        .collect()
}

#[test]
fn a_deep_picture_of_its_own_size_stays_as_it_is() {
    for full_range in [false, true] {
        let settings = Settings {
            depth: 10,
            full_range,
            ..settings([63, 33], [63, 33])
        };
        let picture = noise(&settings, 5);
        assert_eq!(deep(&settings, &picture), values(&picture));
    }
}

#[test]
fn eight_bits_come_out_as_the_nearest_ten() {
    let given = settings([64, 32], [64, 32]);
    let picture: Vec<u8> = (0..samples([64, 32])).map(|i| (i * 7) as u8).collect();
    let narrow: Vec<u16> = picture.iter().map(|&v| 4 * u16::from(v)).collect();
    assert_eq!(deep(&given, &picture), narrow);
    let full = Settings {
        full_range: true,
        ..given
    };
    for (at, (&v, got)) in picture.iter().zip(deep(&full, &picture)).enumerate() {
        let v = f64::from(v);
        let want = match at < 64 * 32 {
            true => v * 1023.0 / 255.0,
            false => (v - 128.0) * 1023.0 / 255.0 + 512.0,
        };
        let want = want.clamp(0.0, 1023.0);
        assert!((f64::from(got) - want).abs() <= 0.55, "{v}: {got}");
    }
}

#[test]
fn a_deep_picture_scaled_is_the_shallow_one_with_two_bits_more() {
    for (input, output) in [
        ([96, 54], [64, 36]),
        ([64, 48], [8, 6]),
        ([63, 47], [41, 61]),
        ([1, 1], [2, 2]),
    ] {
        for (depth, filter) in [
            (10, Filter::Bicubic),
            (10, Filter::Bilinear),
            (8, Filter::Bicubic),
        ] {
            let settings = Settings {
                depth,
                filter,
                ..settings(input, output)
            };
            let picture = noise(&settings, 9);
            let ten = deep(&settings, &picture);
            let eight = scaled(&settings, &picture);
            assert_eq!(ten.len(), eight.len());
            let mut finer = false;
            for (&ten, &eight) in ten.iter().zip(&eight) {
                let apart = f64::from(ten) / 4.0 - f64::from(eight);
                assert!(apart.abs() <= 0.8, "{settings:?}: {ten} for {eight}");
                finer |= ten % 4 != 0;
            }
            assert!(finer || input == [1, 1]);
            // The vector code makes its twins' pictures, and so do rows read one at a time.
            let mut outs = Vec::new();
            let by_row = ByRow {
                picture: &picture,
                settings,
                asked: Default::default(),
            };
            for at in simd::sets() {
                let mut scaler = Scaler::deep_at(at, &settings, &Limits::default()).unwrap();
                let (mut out, mut rows) = (Vec::new(), Vec::new());
                scaler.picture(&picture, &mut out).unwrap();
                scaler.rows(&by_row, &mut rows).unwrap();
                outs.extend([out, rows]);
            }
            assert!(outs.iter().all(|out| values(out) == ten), "{settings:?}");
        }
    }
}

#[test]
fn deep_pictures_keep_their_colours() {
    let matrix = |kr| Matrix { kr, kb: 0.1 };
    let settings = Settings {
        colour: Colour::Matrix {
            from: matrix(0.3),
            to: matrix(0.2),
        },
        ..settings([4, 4], [4, 4])
    };
    let refused = Scaler::deep(&settings, &Limits::default());
    assert!(matches!(refused, Err(Error::Unsupported { .. })));
}
