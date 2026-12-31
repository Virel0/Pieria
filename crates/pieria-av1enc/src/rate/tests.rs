use super::{Controller, KEY_SHARE, MAX_STEP, Rate};
use crate::ec::tests::Lcg;
use crate::tables::ac_q;

fn target(bits_per_second: u64, fps: u32) -> Rate {
    Rate::TargetBitrate {
        bits_per_second,
        frame_rate: (fps, 1),
    }
}

#[test]
fn constant_quality_needs_no_controller_and_empty_targets_are_refused() {
    assert!(
        Controller::new(Rate::ConstantQuality, 100, 8, 60)
            .unwrap()
            .is_none()
    );
    assert!(Controller::new(target(0, 25), 100, 8, 60).is_err());
    let no_rate = Rate::TargetBitrate {
        bits_per_second: 1000,
        frame_rate: (25, 0),
    };
    assert!(Controller::new(no_rate, 100, 8, 60).is_err());
}

#[test]
fn shares_add_up_to_an_interval_s_bits() {
    let c = Controller::new(target(1_000_000, 25), 1000, 8, 100)
        .unwrap()
        .unwrap();
    for n in 1..40u32 {
        let total = c.share(true, n) + f64::from(n - 1) * c.share(false, n);
        assert!(
            (total - 40_000.0 * f64::from(n)).abs() < 1e-6,
            "{n}: {total}"
        );
        assert!(c.share(true, n) <= KEY_SHARE * c.share(false, n) + 1e-9);
    }
}

/// The bits a frame of `samples` takes at `q` in a model unlike the controller's: falling as
/// the step to the power 1.4, with key frames 3 times inter frames and `hardness` drifting.
fn bits(samples: f64, q: u8, key: bool, hardness: f64) -> f64 {
    let step = f64::from(ac_q(8, q));
    hardness * samples * if key { 3.0 } else { 1.0 } * 40.0 / step.powf(1.4)
}

#[test]
fn a_simulated_encoder_settles_at_its_target() {
    // 600 frames whose difficulty drifts and jitters, from quantizers far from the target's:
    // after the first three key frame intervals, every interval of 30 frames averages within
    // 2% of the target, and inter quantizers move at most MAX_STEP a frame.
    let mut rng = Lcg(3);
    let samples = 1920.0 * 1080.0;
    for (bits_per_second, start) in [(2_000_000, 20), (500_000, 200), (8_000_000, 255)] {
        let mut c = Controller::new(target(bits_per_second, 25), samples as u64, 8, start)
            .unwrap()
            .unwrap();
        let interval = 30;
        let mut window = Vec::new();
        let mut last = start;
        for frame in 0..600u32 {
            let key = frame % interval == 0;
            let hardness =
                1.0 + 0.5 * (f64::from(frame) / 90.0).sin() + rng.below(100) as f64 / 500.0;
            let q = c.quantizer(key, interval);
            if !key && frame > 0 {
                assert!(q.abs_diff(last) <= MAX_STEP);
            }
            let b = bits(samples, q, key, hardness);
            c.learn(key, q, b);
            c.spend(key, interval, q, b);
            last = q;
            if frame >= 3 * interval {
                window.push(b);
            }
            if window.len() == interval as usize {
                let average = window.iter().sum::<f64>() / f64::from(interval);
                let per_frame = bits_per_second as f64 / 25.0;
                assert!(
                    (average / per_frame - 1.0).abs() < 0.02,
                    "{bits_per_second} at frame {frame}: {average} vs {per_frame}"
                );
                window.clear();
            }
        }
    }
}

#[test]
fn the_live_pace_gives_key_frames_less_and_pays_back_slower() {
    let controller = |live: bool| {
        let mut c = Controller::new(target(1_000_000, 25), 1 << 20, 8, 100)
            .unwrap()
            .unwrap();
        c.pace(live);
        c
    };
    let (mut plain, mut live) = (controller(false), controller(true));
    // The shares of an interval still add up to its bits.
    let n = 24;
    let whole = |c: &Controller| c.share(true, n) + f64::from(n - 1) * c.share(false, n);
    assert!((whole(&plain) - whole(&live)).abs() < 1e-6);
    assert!((live.share(true, n) / live.share(false, n) - 3.0).abs() < 1e-9);
    // A surplus of one share takes an eighth of it off the next target, or a 48th.
    for (c, frames) in [(&mut plain, 8.0), (&mut live, 48.0)] {
        let share = c.share(false, n);
        c.spend(false, n, 100, 2.0 * share);
        assert!((c.target(false, n) - share * (1.0 - 1.0 / frames)).abs() < 1e-6);
    }
}
