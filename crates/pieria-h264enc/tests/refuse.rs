//! What the encoder refuses, and what a caller may leave undone.

#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[allow(dead_code, reason = "another test uses the rest")]
mod common;

use common::{encoded, moving};
use pieria_core::{Error, Limits, Threads};
use pieria_h264enc::{Frame, Rate, Settings, encode};
use pieria_headers::h264::parse_sequence;
use pieria_headers::nal::annex_b;

const SETTINGS: Settings = Settings {
    width: 64,
    height: 48,
    frame_rate: (25, 1),
    rate: Rate::Quantiser(30),
    between: 3,
    reconstruction: false,
    sample_aspect_ratio: None,
};

/// What starting an encoder of `settings` gives.
fn start(settings: Settings, limits: &Limits) -> Result<(), Error> {
    encode(settings, Threads::ONE, limits, |_| Ok(()))
}

#[test]
fn settings_out_of_range_are_refused() {
    let limits = Limits::default();
    let mut settings = [SETTINGS; 12];
    let [
        zero,
        odd,
        still,
        coarse,
        many,
        none,
        over,
        thin,
        large,
        long,
        wide,
        fine,
    ] = &mut settings;
    zero.width = 0;
    odd.height = 47;
    still.frame_rate = (25, 0);
    coarse.rate = Rate::Quantiser(52);
    many.between = 4;
    let bits = |target, most, buffer| Rate::Bits {
        target,
        most,
        buffer,
    };
    none.rate = bits(0, 100, 100);
    over.rate = bits(101, 100, 100);
    // A twenty-fifth of a second of the rate, less one bit.
    thin.rate = bits(100_000, 100_000, 3_999);
    // More than the highest level's.
    wide.rate = bits(1, 1_000_000_001, 1_000_000_001);
    (large.width, large.height) = (65_534, 65_534);
    long.width = u32::MAX - 1;
    fine.rate = bits(100_000, 100_000, 4_000);
    let [
        zero,
        odd,
        still,
        coarse,
        many,
        none,
        over,
        thin,
        large,
        long,
        wide,
        fine,
    ] = settings.map(|s| start(s, &limits));
    for refused in [zero, still, coarse, many, none, over, thin] {
        assert!(matches!(refused, Err(Error::Invalid { .. })));
    }
    for refused in [odd, large, long, wide] {
        assert!(matches!(refused, Err(Error::Unsupported { .. })));
    }
    fine.unwrap();
    let small = Limits {
        max_allocation: 64 * 48 * 3 / 2 - 1,
        ..limits
    };
    assert!(matches!(
        start(SETTINGS, &small),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn more_memory_than_allowed_in_all_is_refused() {
    let size = |width, height| Settings {
        width,
        height,
        ..SETTINGS
    };
    // 1 GiB in all by default: enough for four thousand lines across, not for eight.
    start(size(4096, 2304), &Limits::default()).unwrap();
    let large = start(size(8192, 4320), &Limits::default());
    assert!(matches!(large, Err(Error::TooLarge { .. })));
    let more = Limits {
        max_allocation: 256 << 20,
        ..Limits::default()
    };
    start(size(8192, 4320), &more).unwrap();
}

#[test]
fn a_frame_of_another_size_is_refused_and_the_next_one_coded() {
    let raw = moving("pan", 64, 48, 1);
    let (y, uv) = raw.split_at(64 * 48);
    let coded = encode(SETTINGS, Threads::new(2), &Limits::default(), |encoder| {
        let short = Frame { y: &y[1..], uv };
        assert!(matches!(
            encoder.push(&short, false),
            Err(Error::Invalid { .. })
        ));
        assert!(encoder.take().is_none());
        encoder.push(&Frame { y, uv }, false)?;
        encoder.finish()?;
        Ok(encoder.take())
    });
    let coded = coded.unwrap().unwrap();
    assert!(coded.key && coded.reconstruction.is_none());
    assert_eq!(coded.data, encoded(SETTINGS, 0, 1, &raw).unwrap()[0].data);
}

#[test]
fn a_job_may_end_before_its_pictures_are_done() {
    let raw = moving("pan", 64, 48, 8);
    for threads in [1, 4] {
        let left = encode(
            SETTINGS,
            Threads::new(threads),
            &Limits::default(),
            |encoder| {
                for frame in raw.as_chunks::<{ 64 * 48 * 3 / 2 }>().0 {
                    let (y, uv) = frame.split_at(64 * 48);
                    encoder.push(&Frame { y, uv }, false)?;
                }
                Err::<(), _>(Error::Truncated { at: 7 })
            },
        );
        assert_eq!(left, Err(Error::Truncated { at: 7 }));
    }
}

#[test]
fn an_encoder_left_with_pictures_in_work_ends() {
    let raw = moving("noise", 64, 48, 1);
    let (y, uv) = raw.split_at(64 * 48);
    for threads in [1, 2, 8] {
        for count in [1, 7, 40] {
            // By a job that returns, that fails and that stops.
            let run = |end: fn() -> Result<(), Error>| {
                encode(SETTINGS, Threads::new(threads), &Limits::default(), |e| {
                    (0..count).try_for_each(|_| e.push(&Frame { y, uv }, false))?;
                    end()
                })
            };
            run(|| Ok(())).unwrap();
            assert!(matches!(
                run(|| Err(Error::Truncated { at: 7 })),
                Err(Error::Truncated { at: 7 })
            ));
            let stopped = std::panic::catch_unwind(|| run(|| panic!("as the test asks")));
            assert!(stopped.is_err());
        }
    }
}

#[test]
fn an_encoder_left_with_rows_waiting_for_each_other_ends() {
    // Wide enough for a row to come up with the one above.
    let raw = moving("noise", 640, 96, 1);
    let (y, uv) = raw.split_at(640 * 96);
    let settings = Settings {
        width: 640,
        height: 96,
        ..SETTINGS
    };
    for threads in [1, 2, 4, 16] {
        for count in [5, 9, 14] {
            let left = encode(settings, Threads::new(threads), &Limits::default(), |e| {
                (0..count).try_for_each(|_| e.push(&Frame { y, uv }, false))?;
                Err::<(), _>(Error::Truncated { at: 7 })
            });
            assert_eq!(left, Err(Error::Truncated { at: 7 }));
        }
    }
}

#[test]
fn a_stream_says_its_pixels_shape_where_it_is_told_one() {
    let raw = moving("pan", 64, 48, 1);
    for shape in [None, Some([1280, 1281]), Some([64, 45])] {
        let settings = Settings {
            sample_aspect_ratio: shape,
            ..SETTINGS
        };
        let coded = encoded(settings, 0, 1, &raw).unwrap();
        let units = annex_b(&coded[0].data);
        let sequence = units.iter().find(|u| u[0] & 0x1F == 7).unwrap();
        let sps = parse_sequence(sequence, &Limits::default()).unwrap();
        let vui = sps.vui.unwrap();
        assert_eq!(vui.sample_aspect_ratio.map(<[u16; 2]>::from), shape);
        // What follows it still reads.
        assert!(vui.timing.is_some());
    }
    for shape in [[0, 1], [1, 0]] {
        let settings = Settings {
            sample_aspect_ratio: Some(shape),
            ..SETTINGS
        };
        let refused = start(settings, &Limits::default());
        assert!(matches!(refused, Err(Error::Invalid { .. })), "{shape:?}");
    }
}
