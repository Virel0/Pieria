//! The steep controller on frames whose bits fall much faster than one over the step, as
//! frames of noise do, where the plain one swings between two quantizers.

use super::{Controller, Rate};
use crate::tables::ac_q;

const SAMPLES: f64 = 1920.0 * 1080.0;

/// The bits a frame takes at `q` where they fall as the step to the power `slope`: 20 KB
/// at quantizer 144 for an inter frame, and 1.2 times as many for a key frame.
fn bits(q: u8, key: bool, slope: f64) -> f64 {
    let fall = f64::from(ac_q(8, 144)) / f64::from(ac_q(8, q));
    160_000.0 * fall.powf(slope) * if key { 1.2 } else { 1.0 }
}

/// Sixty frames, a key frame first, of bits falling as the step to `slope`, at a target of
/// `rate` bits a second and 30 frames a second, from quantizer 120: each frame's quantizer
/// and bits.
fn run(rate: u64, slope: f64, steep: bool) -> Vec<(u8, f64)> {
    let target = Rate::TargetBitrate {
        bits_per_second: rate,
        frame_rate: (30, 1),
    };
    let mut c = Controller::new(target, SAMPLES as u64, 8, 120)
        .unwrap()
        .unwrap();
    c.steep(steep);
    let interval = 180;
    (0..60)
        .map(|frame| {
            let key = frame == 0;
            let mut q = c.quantizer(key, interval);
            let mut took = bits(q, key, slope);
            c.learn(key, q, took);
            let aim = c.target(key, interval);
            if key && (took < aim / 2.0 || took > aim * 2.0) {
                q = c.key_again(interval, q, took);
                took = bits(q, key, slope);
                c.learn(key, q, took);
            }
            c.spend(key, interval, q, took);
            (q, took)
        })
        .collect()
}

/// The widest two quantizers of `frames` lie apart.
fn swing(frames: &[(u8, f64)]) -> u8 {
    let q = frames.iter().map(|f| f.0);
    q.clone().max().unwrap_or(0) - q.min().unwrap_or(0)
}

#[test]
fn a_steep_controller_settles_where_the_plain_one_swings() {
    for rate in [2_500_000, 10_000_000, 20_000_000] {
        // Bits falling as the fifth power of the step: the plain controller, which takes
        // them to fall as the first, overshoots each way, frame after frame.
        let plain = run(rate, 5.0, false);
        let steep = run(rate, 5.0, true);
        let (plain_swing, steep_swing) = (swing(&plain[30..]), swing(&steep[30..]));
        assert!(
            plain_swing >= 12,
            "{rate}: the plain one swings {plain_swing}"
        );
        assert!(
            steep_swing <= 3,
            "{rate}: the steep one swings {steep_swing}"
        );
        // And it spends what it was given: the last 30 frames within 3 % of their share.
        let spent: f64 = steep[30..].iter().map(|f| f.1).sum();
        let share = 30.0 * rate as f64 / 30.0;
        assert!(
            (spent / share - 1.0).abs() < 0.03,
            "{rate}: {spent} of {share}"
        );
    }
}

#[test]
fn a_steep_controller_follows_bits_that_fall_as_the_model_says() {
    // Bits falling as one over the step: nothing to damp, and the target is met as the
    // plain controller meets it.
    for rate in [2_500_000, 20_000_000] {
        let steep = run(rate, 1.0, true);
        assert!(swing(&steep[30..]) <= 2);
        let spent: f64 = steep[30..].iter().map(|f| f.1).sum();
        assert!((spent / rate as f64 - 1.0).abs() < 0.03, "{rate}: {spent}");
    }
}

#[test]
fn a_key_frame_is_coded_again_no_finer_than_a_square_law_gives() {
    let target = Rate::TargetBitrate {
        bits_per_second: 10_000_000,
        frame_rate: (30, 1),
    };
    let fresh = |steep: bool| {
        let mut c = Controller::new(target, SAMPLES as u64, 8, 120)
            .unwrap()
            .unwrap();
        c.steep(steep);
        c
    };
    let step = |q: u8| f64::from(ac_q(8, q));
    // A key frame that took a quarter of its aim at quantizer 120.
    let (mut plain, mut steep) = (fresh(false), fresh(true));
    let took = plain.target(true, 180) / 4.0;
    plain.learn(true, 120, took);
    steep.learn(true, 120, took);
    // The plain controller asks for a quarter of the step; the steep one for half.
    let (p, s) = (
        plain.key_again(180, 120, took),
        steep.key_again(180, 120, took),
    );
    assert_eq!(p, plain.quantizer(true, 180));
    assert!((step(p) / step(120) - 0.25).abs() < 0.02, "{p}");
    assert!((step(s) / step(120) - 0.5).abs() < 0.02, "{s}");
    // One that took four times its aim is coded again coarser, as the model says.
    let (mut plain, mut steep) = (fresh(false), fresh(true));
    let took = plain.target(true, 180) * 4.0;
    plain.learn(true, 120, took);
    steep.learn(true, 120, took);
    let again = steep.key_again(180, 120, took);
    assert_eq!(again, plain.key_again(180, 120, took));
    assert!(again > 120);
}
