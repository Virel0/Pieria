//! What the encoder refuses: settings it can't code, and pictures of another size.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::{Error, Limits, Threads};
use pieria_hevcenc::{Frame, Rate, Settings, encode};

const GOOD: Settings = Settings {
    width: 64,
    height: 48,
    bit_depth: 8,
    frame_rate: (30, 1),
    rate: Rate::Quantiser(30),
    between: 3,
    reconstruction: false,
    sample_aspect_ratio: None,
};

fn refused(settings: Settings, limits: &Limits) -> Error {
    encode(settings, Threads::new(1), limits, |_| Ok(())).unwrap_err()
}

#[test]
fn settings_that_cannot_be_coded_are_refused() {
    let limits = Limits::default();
    let invalid = |s: Settings| matches!(refused(s, &limits), Error::Invalid { .. });
    assert!(invalid(Settings { width: 63, ..GOOD }));
    assert!(invalid(Settings { height: 47, ..GOOD }));
    assert!(invalid(Settings { width: 8, ..GOOD }));
    assert!(invalid(Settings { height: 0, ..GOOD }));
    assert!(invalid(Settings {
        frame_rate: (0, 1),
        ..GOOD
    }));
    assert!(invalid(Settings {
        frame_rate: (30, 0),
        ..GOOD
    }));
    assert!(invalid(Settings { between: 4, ..GOOD }));
    assert!(invalid(Settings {
        rate: Rate::Quantiser(52),
        ..GOOD
    }));
    assert!(invalid(Settings {
        sample_aspect_ratio: Some([0, 1]),
        ..GOOD
    }));
    let unsupported = |s: Settings| matches!(refused(s, &limits), Error::Unsupported { .. });
    assert!(unsupported(Settings {
        bit_depth: 9,
        ..GOOD
    }));
    assert!(unsupported(Settings {
        bit_depth: 12,
        ..GOOD
    }));
    // Past the largest level's pictures, and past its samples a second.
    for [width, height] in [
        [u32::MAX - 1, u32::MAX - 1],
        [u32::MAX - 1, 16],
        [16, 16890],
    ] {
        assert!(unsupported(Settings {
            width,
            height,
            ..GOOD
        }));
    }
    assert!(unsupported(Settings {
        width: 16384,
        height: 8192,
        ..GOOD
    }));
    assert!(unsupported(Settings {
        width: 8192,
        height: 4320,
        frame_rate: (240, 1),
        ..GOOD
    }));
    encode(GOOD, Threads::new(1), &limits, |_| Ok(())).unwrap();
}

#[test]
fn pictures_past_the_limits_are_refused() {
    let limits = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    let large = Settings {
        width: 1920,
        height: 1080,
        ..GOOD
    };
    assert!(matches!(refused(large, &limits), Error::TooLarge { .. }));
    encode(GOOD, Threads::new(1), &limits, |_| Ok(())).unwrap();
}

#[test]
fn a_picture_of_another_size_is_refused() {
    let limits = Limits::default();
    encode(GOOD, Threads::new(2), &limits, |encoder| {
        let (y, uv) = (vec![0; 64 * 48], vec![0; 64 * 24]);
        for (y, uv) in [(&y[1..], &uv[..]), (&y[..], &uv[1..]), (&[][..], &[][..])] {
            let wrong = encoder.push(&Frame { y, uv }, false).unwrap_err();
            assert!(matches!(wrong, Error::Invalid { .. }));
        }
        encoder.push(&Frame { y: &y, uv: &uv }, false)?;
        encoder.finish()?;
        assert!(encoder.take().is_some_and(|c| c.key && c.number == 0));
        assert!(encoder.take().is_none());
        Ok(())
    })
    .unwrap();
    // Ten bits take two bytes a sample.
    let ten = Settings {
        bit_depth: 10,
        ..GOOD
    };
    encode(ten, Threads::new(1), &limits, |encoder| {
        let (y, uv) = (vec![0; 64 * 48], vec![0; 64 * 24]);
        assert!(encoder.push(&Frame { y: &y, uv: &uv }, false).is_err());
        let (y, uv) = (vec![0; 2 * 64 * 48], vec![0; 2 * 64 * 24]);
        encoder.push(&Frame { y: &y, uv: &uv }, false)
    })
    .unwrap();
}
