//! Streams made to a bit rate against the hypothetical reference decoder's rules for its buffer
//! (ITU-T H.264, C.1.2 and C.3), on what a rate control likes least, and against the most a
//! picture may take (A.3.1).

#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[allow(dead_code, reason = "another test uses the rest")]
mod common;

use common::{encoded, moving};
use pieria_h264enc::{Coded, Rate, Settings};

/// The least a buffer of `size` bits, filling at `rate` bits a second, holds when a picture of
/// `coded` has left it: each leaves whole at its time, a `frames`th of a second after the one
/// before, and filling stops when it is full. The first leaves at nine tenths. In bits, below
/// 0 if a picture hadn't come whole.
fn least(coded: &[Coded], (rate, size): (f64, f64), frames: f64) -> f64 {
    let mut held = 0.9 * size;
    let mut least = held;
    for c in coded {
        held -= 8.0 * c.data.len() as f64;
        least = least.min(held);
        held = (held + rate / frames).min(size);
    }
    least
}

#[test]
fn no_picture_comes_late_and_the_rate_is_the_one_asked_for() {
    for (kind, [target, most, buffer], fps, lowest) in [
        ("pan", [40_000, 40_000, 80_000], 25, 0.8),
        ("zoom", [20_000, 20_000, 40_000], 30, 0.8),
        ("cuts", [30_000, 30_000, 60_000], 25, 0.8),
        ("cuts", [30_000, 60_000, 60_000], 25, 0.8),
        ("noise", [120_000, 120_000, 140_000], 25, 0.8),
        ("noise", [200_000, 300_000, 200_000], 50, 0.8),
        // Room for no more than seven pictures of the mean size, and a cut every nine: some of
        // the rate has to go unused.
        ("cuts", [80_000, 80_000, 22_400], 25, 0.5),
    ] {
        let settings = Settings {
            width: 80,
            height: 64,
            frame_rate: (fps, 1),
            rate: Rate::Bits {
                target,
                most,
                buffer,
            },
            between: 3,
            reconstruction: false,
        };
        let frames = 8 * i64::from(fps);
        let raw = moving(kind, 80, 64, frames);
        let coded = encoded(settings, 60, 4, &raw).unwrap();
        let least = least(&coded, (most as f64, buffer as f64), f64::from(fps));
        let bits: usize = coded.iter().map(|c| 8 * c.data.len()).sum();
        let rate = bits as f64 * f64::from(fps) / frames as f64;
        let share = rate / target as f64;
        let name = format!("{kind} at {target}: {share:.2} of it, least {least}");
        println!("{name}");
        assert!(least >= 0.0, "{name}");
        assert!((lowest..1.25).contains(&share), "{name}");
    }
}

#[test]
fn no_picture_takes_more_than_its_level_allows() {
    // Noise that the finest quantiser would keep whole, at sizes of which the levels allow half
    // of the samples' bits.
    for (width, height) in [(64, 48), (176, 144), (352, 288)] {
        let settings = Settings {
            width,
            height,
            frame_rate: (5, 1),
            rate: Rate::Quantiser(0),
            between: 1,
            reconstruction: false,
        };
        let raw = moving("noise", width, height, 6);
        for c in encoded(settings, 3, 3, &raw).unwrap() {
            let size = c.data.len();
            let most = (width * height * 3 / 2 / 2) as usize;
            println!("{width}x{height}: {size} of {most}");
            assert!(size <= most, "{width}x{height}: {size} bytes over {most}");
            assert!(
                2 * size > most,
                "{width}x{height}: only {size} bytes of {most}"
            );
        }
    }
}
