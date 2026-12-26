//! Dolby Vision profile 5 tone-mapped on the processor by `pieria-scale`, beside the pass and the
//! picture shader's maths one after the other.

use pieria_core::Threads;
use pieria_dolby_vision::{Picture, Quick, Step, compose, to_hdr10};

use super::processor::asked;
use super::*;
use crate::picture::dovi::tests::{Rng, fixture};

const SIZE: [u32; 2] = [96, 72];

/// What the processor makes of `base`, `s` being the settings for its HDR10.
fn made(s: &Settings, step: &Step, base: &Picture) -> Vec<u8> {
    let limits = Limits::default();
    let quick = Quick::new(&step.composer);
    let (mut composed, mut out) = (Vec::new(), Vec::new());
    let given = reference::pack(&s.input, &base.planes);
    quick
        .picture(&given, base.size, Threads::ONE, &limits, &mut composed)
        .unwrap();
    let mut asked = asked(s);
    asked.depth = quick.depths()[1];
    let mut scaler = pieria_scale::Scaler::new(&asked, &limits).unwrap();
    let parts = step.conversion.parts();
    scaler
        .code(&pieria_scale::Coding {
            zeros: parts.offset.map(|o| o * parts.scale),
            signals: parts.ycc,
            light: parts.lms_to_rgb,
        })
        .unwrap();
    scaler.picture(&composed, &mut out).unwrap();
    out
}

/// The settings for `step`'s HDR10 to be tone-mapped at `size`.
fn settings_for(step: &Step, size: [u32; 2]) -> Settings {
    let light = Light {
        mastering_peak: Some(step.mastering.peak),
        mastering_black: Some(step.mastering.black),
        max_cll: None,
    };
    Settings {
        colour: tone_map(Transfer::Pq, light),
        ..settings(layout(SIZE, 10, false), layout(size, 8, false))
    }
}

/// How many of `pairs` lie apart by each difference, as the mean one, the share of those more than
/// one apart, and the largest.
fn apart(pairs: impl Iterator<Item = (u8, u8)>) -> (f64, f64, usize) {
    let mut count = [0usize; 256];
    pairs.for_each(|(a, b)| count[usize::from(a.abs_diff(b))] += 1);
    let all = count.iter().sum::<usize>() as f64;
    let sum: usize = count.iter().enumerate().map(|(by, n)| by * n).sum();
    let over: usize = count[2..].iter().sum();
    let most = count.iter().rposition(|&n| n > 0).unwrap();
    (sum as f64 / all, over as f64 / all, most)
}

/// A base layer whose samples `of` gives by plane and place.
fn base(mut of: impl FnMut(usize, usize, usize) -> u16) -> Picture {
    let [wide, high] = SIZE.map(|n| n as usize);
    let planes = [0, 1, 2].map(|plane| {
        let step = if plane > 0 { 2 } else { 1 };
        let places = (0..high).step_by(step);
        let places = places.flat_map(|y| (0..wide).step_by(step).map(move |x| (x, y)));
        places.map(|(x, y)| of(plane, x, y)).collect()
    });
    Picture { size: SIZE, planes }
}

#[test]
fn colours_of_profile_5_are_what_the_maths_makes_without_ten_bits_between() {
    let mut rng = Rng(3);
    let mut pairs = Vec::new();
    for tag in 0..40 {
        let step = fixture(tag, tag % 2 == 0);
        let s = settings_for(&step, SIZE);
        // Blocks of one colour each, looked at in the middle, where no filter reaches another.
        let colours: Vec<[u16; 3]> = (0..48)
            .map(|_| [900, 400, 400].map(|n| rng.below(n) as u16))
            .map(|[y, cb, cr]| [y, 312 + cb, 312 + cr])
            .collect();
        let base = base(|plane, x, y| colours[y / 12 * 8 + x / 12][plane]);
        let out = reference::unpack(&s.output, &made(&s, &step, &base));
        let to = reference::Codes::of(&s.output);
        for (n, colour) in colours.iter().enumerate() {
            let [p, t] = step.composer.chroma(*colour);
            let ipt = [step.composer.luma(colour[0]), p, t].map(f64::from);
            let [y, cb, cr] = step.conversion.ycbcr(ipt);
            let [y, cb, cr] = reference::convert(&s.colour, y, [cb, cr]);
            let exact = [to.luma_out(y), to.chroma_out(cb), to.chroma_out(cr)];
            let (x, y) = (n % 8, n / 8);
            let places = [(12 * y + 6) * 96 + 12 * x + 6, (6 * y + 3) * 48 + 6 * x + 3];
            for (plane, exact) in exact.into_iter().enumerate() {
                pairs.push((exact as u8, out[plane][places[plane.min(1)]] as u8));
            }
        }
    }
    let (mean, over, most) = apart(pairs.into_iter());
    assert!(mean < 0.02 && most <= 1, "{mean}, {over}, {most}");
}

#[test]
fn pictures_of_profile_5_come_out_near_the_shaders() {
    let limits = Limits::default();
    let mut rng = Rng(3);
    for smooth in [true, false] {
        for size in [SIZE, [64, 48], [48, 36]] {
            let mut pairs = Vec::new();
            for tag in 0..8 {
                let step = fixture(tag, tag % 2 == 0);
                let s = settings_for(&step, size);
                let base = base(|plane, x, y| {
                    if !smooth {
                        return match plane {
                            0 => rng.below(900) as u16,
                            _ => 312 + rng.below(400) as u16,
                        };
                    }
                    let [x, y] = [x as f64 / 96.0, y as f64 / 72.0];
                    let code = match plane {
                        0 => 450.0 + 440.0 * (7.0 * x + 3.0 * y).sin(),
                        1 => 512.0 + 150.0 * (5.0 * y + tag as f64).sin(),
                        _ => 512.0 + 150.0 * (4.0 * x - 5.0 * y).cos(),
                    };
                    code.round() as u16
                });
                let composed = compose(&step.composer, &base, &limits).unwrap();
                let hdr10 = to_hdr10(&step.conversion, &composed, &limits).unwrap();
                let exact = run(&s, &reference::pack(&s.input, &hdr10.planes));
                pairs.extend(exact.into_iter().zip(made(&s, &step, &base)));
            }
            let (mean, over, most) = apart(pairs.into_iter());
            // The pass converts before scaling and rounds to 10 bits, whose steps show where a colour
            // lies outside BT.709; pieria-scale converts what it has scaled. The two part on noise,
            // where colours beside each other have nothing in common.
            let (most_mean, most_over) = if smooth { (0.2, 0.02) } else { (5.0, 0.8) };
            let what = format!("{smooth} {size:?}: {mean}, {over}, {most}");
            assert!(mean < most_mean && over < most_over, "{what}");
        }
    }
}
