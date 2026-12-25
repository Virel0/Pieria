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

/// Pictures of a scene that a rate control finds easy or hard, 160 × 96: `still` ones, a `pan`,
/// `noise`, and squares of 8 or of 32 samples whose tones are new in every picture.
fn scene(kind: &str, frames: std::ops::Range<i64>) -> Vec<u8> {
    let (width, height) = (160, 96);
    let side = match kind {
        "still" => return moving("pan", width, height, 1).repeat(frames.count()),
        "pan" | "noise" => return moving(kind, width, height, frames.end - frames.start),
        "small" => 8,
        _ => 32,
    };
    let mut out = Vec::new();
    for f in frames {
        let tone = |x: u32, y: u32| {
            let n = 2_654_435_761 * u64::from(x / side) + 2_246_822_519 * u64::from(y / side);
            let n = (n + 668_265_263 * f as u64) & 0xFFFF_FFFF;
            (((n ^ (n >> 15)) * 2_654_435_761) >> 24) as u8
        };
        let luma = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        out.extend(luma.map(|(x, y)| tone(x, y)));
        out.resize(out.len() + (width * height / 2) as usize, 128);
    }
    out
}

const SCENE: Settings = Settings {
    width: 160,
    height: 96,
    frame_rate: (25, 1),
    rate: Rate::Quantiser(51),
    between: 3,
    reconstruction: false,
};

#[test]
fn no_picture_comes_late_where_the_coarsest_quantiser_would_do() {
    // Two scenes of two seconds each, one of them noise, which that quantiser alone spends more on
    // than comes in.
    let target = 100_000;
    let rate = Rate::Bits {
        target,
        most: target,
        buffer: 2 * target,
    };
    for (a, b) in [
        ("still", "noise"),
        ("pan", "noise"),
        ("large", "noise"),
        ("noise", "pan"),
    ] {
        let raw = [scene(a, 0..50), scene(b, 50..100)].concat();
        let left = |rate| {
            let coded = encoded(Settings { rate, ..SCENE }, 100, 4, &raw).unwrap();
            least(&coded, (1e5, 2e5), 25.0) / 2e5
        };
        let (coarsest, least) = (left(SCENE.rate), left(rate));
        println!("{a} then {b}: {least:.2}, at the coarsest quantiser {coarsest:.2}");
        assert!(coarsest > 0.1);
        assert!(least >= 0.0, "{a} then {b}: {least:.2}");
    }
}

#[test]
fn no_picture_comes_late_where_even_the_coarsest_quantiser_takes_too_much() {
    let target = 40_000;
    let rate = Rate::Bits {
        target,
        most: target,
        buffer: 2 * target,
    };
    for (a, b) in [("still", "noise"), ("large", "noise"), ("noise", "large")] {
        let raw = [scene(a, 0..50), scene(b, 50..100)].concat();
        let left = |rate| {
            let coded = encoded(Settings { rate, ..SCENE }, 100, 4, &raw).unwrap();
            least(&coded, (4e4, 8e4), 25.0) / 8e4
        };
        let (coarsest, least) = (left(SCENE.rate), left(rate));
        println!("{a} then {b}: {least:.2}, at the coarsest quantiser {coarsest:.2}");
        assert!(coarsest < 0.0);
        assert!(least >= 0.0, "{a} then {b}: {least:.2}");
    }
}

#[test]
fn an_easy_scene_after_a_hard_one_soon_has_the_rate_again() {
    // Noise would take several times this at any quantiser, so it leaves the buffer low and the rate
    // overspent.
    let target = 60_000;
    let rate = Rate::Bits {
        target,
        most: target,
        buffer: 2 * target,
    };
    let raw = [scene("noise", 0..100), scene("pan", 0..150)].concat();
    let coded = encoded(Settings { rate, ..SCENE }, 0, 4, &raw).unwrap();
    let second = |n: u64| {
        let of = coded.iter().filter(|c| c.number / 25 == n);
        of.map(|c| 8 * c.data.len() as u64).sum::<u64>() as f64 / target as f64
    };
    let seconds: Vec<f64> = (0..10).map(second).collect();
    println!("{seconds:.2?}");
    assert!(seconds[..4].iter().sum::<f64>() > 4.0);
    assert!(seconds[7..].iter().all(|&s| s > 0.7), "{seconds:.2?}");
}

#[test]
fn a_cut_to_a_simpler_scene_is_one_and_a_fast_pan_has_none() {
    let keys = |settings, raw: &[u8]| -> Vec<u64> {
        let coded = encoded(settings, 0, 4, raw).unwrap();
        coded.iter().filter(|c| c.key).map(|c| c.number).collect()
    };
    for (a, b) in [("noise", "pan"), ("small", "large"), ("noise", "large")] {
        let raw = [scene(a, 0..20), scene(b, 0..20)].concat();
        assert_eq!(keys(SCENE, &raw), [0, 20], "{a} then {b}");
    }
    // Squares of 8 samples that move by 31 and 17 a picture.
    let still = |x: u32, y: u32| {
        let n = (2_654_435_761 * u64::from(x / 8) + 2_246_822_519 * u64::from(y / 8)) & 0xFFFF_FFFF;
        (((n ^ (n >> 15)) * 2_654_435_761) >> 24) as u8
    };
    let mut raw = Vec::new();
    for f in 0..40 {
        let luma = (0..192).flat_map(|y| (0..320).map(move |x| (x, y)));
        raw.extend(luma.map(|(x, y)| still(x + 31 * f, y + 17 * f)));
        raw.resize(raw.len() + 320 * 96, 128);
    }
    let large = Settings {
        width: 320,
        height: 192,
        ..SCENE
    };
    assert_eq!(keys(large, &raw), [0]);
}

#[test]
fn no_picture_takes_more_than_its_level_allows() {
    // Noise that finer quantisers would keep whole. The levels of these sizes allow a picture half
    // of its samples' bits at five a second, and a quarter at as many macroblocks a second as
    // 720p has at 30: more than the coarsest quantiser takes, but not by half.
    for (width, height, fps, share) in [
        (64, 48, 5, 2),
        (176, 144, 5, 2),
        (352, 288, 5, 2),
        (352, 288, 272, 4),
    ] {
        for qp in [0, 30] {
            let settings = Settings {
                width,
                height,
                frame_rate: (fps, 1),
                rate: Rate::Quantiser(qp),
                between: 1,
                reconstruction: false,
            };
            let raw = moving("noise", width, height, 4);
            for c in encoded(settings, 3, 3, &raw).unwrap() {
                let size = c.data.len();
                let blocks = width.div_ceil(16) * height.div_ceil(16);
                let most = (blocks * 384 / share) as usize;
                let name = format!("{width}x{height} at {qp}: {size} of {most}");
                println!("{name}");
                assert!(size <= most, "{name}");
                assert!(qp > 0 || 2 * size > most, "{name}");
            }
        }
    }
}
