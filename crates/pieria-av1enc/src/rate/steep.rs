//! The steep controller on frames whose bits fall much faster than one over the step, as
//! frames of noise do, where the plain one swings between two quantizers.

use super::{Controller, MAX_SLOPE, MOVED, Rate};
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

/// A steep controller for 10 Mbit/s at 30 frames a second over frames of `depth` bits,
/// from quantizer 120.
fn fresh(depth: u8) -> Controller {
    let target = Rate::TargetBitrate {
        bits_per_second: 10_000_000,
        frame_rate: (30, 1),
    };
    let mut c = Controller::new(target, SAMPLES as u64, depth, 120)
        .unwrap()
        .unwrap();
    c.steep(true);
    c
}

#[test]
fn the_slope_is_measured_only_where_the_step_moved_a_twentieth() {
    let step = |q: u8| f64::from(ac_q(8, q));
    // One quantizer apart the step moves under a twentieth: whatever the bits did, the
    // slope stays.
    assert!((step(121) / step(120)).ln() < MOVED);
    let mut c = fresh(8);
    c.learn(false, 120, 80_000.0);
    c.learn(false, 121, 10_000.0);
    assert_eq!(c.slope, 1.0);
    // The first quantizer a twentieth away measures it: bits falling as the cube of the
    // step move the slope halfway from 1 to 3.
    let far = (121..=u8::MAX)
        .find(|&q| (step(q) / step(121)).ln() >= MOVED)
        .unwrap();
    assert!((step(far - 1) / step(121)).ln() < MOVED);
    let took = 10_000.0 * (step(121) / step(far)).powi(3);
    let mut near = c.clone();
    near.learn(false, far - 1, 5_000.0);
    assert_eq!(near.slope, 1.0);
    c.learn(false, far, took);
    assert!((c.slope - 2.0).abs() < 1e-9, "{}", c.slope);
    // A finer step counts as a coarser one does.
    let mut c = fresh(8);
    c.learn(false, far, took);
    c.learn(false, 121, 10_000.0);
    assert!((c.slope - 2.0).abs() < 1e-9, "{}", c.slope);
}

#[test]
fn the_slope_stays_between_one_and_the_steepest() {
    // Bits falling a thousandfold over one move of the step: each measurement counts as
    // the steepest slope and no more, so the slope nears it and never passes it.
    let mut c = fresh(8);
    let mut bits = 1e9;
    for (n, q) in (100..=220).step_by(8).enumerate() {
        c.learn(false, q, bits);
        bits /= 1000.0;
        let most = 8.0 - 7.0 * 0.5f64.powi(n as i32);
        assert!((c.slope - most).abs() < 1e-9, "{q}: {}", c.slope);
    }
    assert!(c.slope > 7.99 && c.slope <= MAX_SLOPE);
    // Bits that rose with the step, or stood still, count as a slope of 1.
    let mut c = fresh(8);
    c.slope = 3.0;
    c.learn(false, 120, 10_000.0);
    c.learn(false, 150, 20_000.0);
    assert!((c.slope - 2.0).abs() < 1e-9, "{}", c.slope);
    c.learn(false, 120, 20_000.0);
    assert!((c.slope - 1.5).abs() < 1e-9, "{}", c.slope);
}

#[test]
fn a_frame_of_no_bits_measures_nothing() {
    // No bits after some: no slope comes of it, and none of the frame after either, which
    // has no bits to compare its own with.
    let mut c = fresh(8);
    c.learn(false, 120, 10_000.0);
    c.learn(false, 150, 0.0);
    assert_eq!(c.slope, 1.0);
    assert!(c.before.is_none());
    c.learn(false, 100, 50_000.0);
    assert_eq!(c.slope, 1.0);
    // The frame after that is measured again.
    let step = |q: u8| f64::from(ac_q(8, q));
    c.learn(false, 130, 50_000.0 * (step(100) / step(130)).powi(5));
    assert!((c.slope - 3.0).abs() < 1e-9, "{}", c.slope);
    // The model of a frame that took nothing asks for the finest step: an inter frame
    // goes as far finer as it may, and a key frame is coded again at the finest.
    let mut c = fresh(8);
    c.learn(true, 120, 0.0);
    assert_eq!(c.key_again(180, 120, 0.0), 1);
    c.spend(true, 180, 120, 0.0);
    c.learn(false, 120, 0.0);
    c.spend(false, 180, 120, 0.0);
    assert_eq!(c.quantizer(false, 180), 120 - super::MAX_STEP);
    assert!(c.slope.is_finite() && c.buffer.is_finite());
}

#[test]
fn ten_bit_frames_are_measured_by_their_own_steps() {
    let step = |q: u8| f64::from(ac_q(10, q));
    assert!(step(120) > 3.0 * f64::from(ac_q(8, 120)));
    // Bits falling as the cube of the 10-bit step: the slope moves halfway from 1 to 3.
    let mut c = fresh(10);
    let took = c.target(false, 180) * 1.5;
    c.learn(false, 120, took);
    c.spend(false, 180, 120, took);
    let next = took * (step(120) / step(140)).powi(3);
    c.learn(false, 140, next);
    c.spend(false, 180, 140, next);
    assert!((c.slope - 2.0).abs() < 1e-9, "{}", c.slope);
    // The next quantizer is the first whose 10-bit step is as far from the last as the
    // model's ratio to the power one over the slope.
    let model = c.hardness[1].unwrap() * SAMPLES / c.target(false, 180);
    let wanted = step(140) * (model / step(140)).sqrt();
    let q = c.quantizer(false, 180);
    assert!(q.abs_diff(140) < super::MAX_STEP, "{q}");
    assert!(step(q) >= wanted && step(q - 1) < wanted, "{q}");
    // A key frame at a quarter of its aim is coded again at half the 10-bit step.
    let mut c = fresh(10);
    let took = c.target(true, 180) / 4.0;
    c.learn(true, 120, took);
    let again = c.key_again(180, 120, took);
    assert!((step(again) / step(120) - 0.5).abs() < 0.02, "{again}");
}

#[test]
fn a_key_frame_coded_again_is_never_coarser_than_a_finer_model_asks() {
    // Whenever the model wants a key frame finer after it missed its aim by half or
    // twice, the steep controller's quantizer lies between the model's and the frame's.
    for depth in [8, 10] {
        for q in (20..=255).step_by(5) {
            for share in [0.01, 0.1, 0.3, 0.49, 2.1, 5.0, 40.0] {
                // A first key frame, and one after another 8 times or a twentieth as hard.
                for earlier in [None, Some(8.0), Some(0.05)] {
                    let mut c = fresh(depth);
                    if let Some(harder) = earlier {
                        c.learn(true, q, c.target(true, 180) * share * harder);
                    }
                    let took = c.target(true, 180) * share;
                    c.learn(true, q, took);
                    let (model, again) = (c.quantizer(true, 180), c.key_again(180, q, took));
                    if model < q {
                        assert!(model <= again && again <= q, "{depth} {q} {share}");
                    } else {
                        assert_eq!(again, model);
                    }
                }
            }
        }
    }
}
