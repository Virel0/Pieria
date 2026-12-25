//! What the encoder refuses, and what a caller may leave undone.

#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

mod common;

use common::{encoded, moving};
use pieria_core::{Error, Limits, Threads};
use pieria_h264enc::{Frame, Settings, encode};

const SETTINGS: Settings = Settings {
    width: 64,
    height: 48,
    frame_rate: (25, 1),
    qp: 30,
    reconstruction: false,
};

/// What starting an encoder of `settings` gives.
fn start(settings: Settings, limits: &Limits) -> Result<(), Error> {
    encode(settings, Threads::ONE, limits, |_| Ok(()))
}

#[test]
fn settings_out_of_range_are_refused() {
    let limits = Limits::default();
    let mut settings = [SETTINGS; 7];
    let [zero, odd, still, coarse, large, long, fine] = &mut settings;
    zero.width = 0;
    odd.height = 47;
    still.frame_rate = (25, 0);
    coarse.qp = 52;
    (large.width, large.height) = (65_534, 65_534);
    long.width = u32::MAX - 1;
    fine.qp = 51;
    let [zero, odd, still, coarse, large, long, fine] = settings.map(|s| start(s, &limits));
    for refused in [zero, still, coarse] {
        assert!(matches!(refused, Err(Error::Invalid { .. })));
    }
    for refused in [odd, large, long] {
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
