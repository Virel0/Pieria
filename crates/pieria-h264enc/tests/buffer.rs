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
            sample_aspect_ratio: None,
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
    sample_aspect_ratio: None,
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

/// A tone from 0 to 255 at (`x`, `y`) of the texture `seed`: random ones at the corners of cells
/// of `cell` samples, and between those in proportion.
fn texture((x, y): (f64, f64), cell: f64, seed: i64) -> f64 {
    let (x, y) = (x / cell, y / cell);
    let (across, down) = (x - x.floor(), y - y.floor());
    let corner = |a: i64, b: i64| random(x.floor() as i64 + a, y.floor() as i64 + b, seed) as f64;
    let row = |b| corner(0, b) * (1.0 - across) + corner(1, b) * across;
    row(0) * (1.0 - down) + row(1) * down
}

/// 0 to 255 by `x`, `y` and `seed`.
fn random(x: i64, y: i64, seed: i64) -> i64 {
    let n = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    let n = (n ^ seed.wrapping_mul(0xC2B2_AE3D)) as u64;
    let n = (n ^ (n >> 15)).wrapping_mul(0x2545_F491_4F6C_DD1D);
    ((n ^ (n >> 29)) & 255) as i64
}

/// Sample (`x`, `y`) of plane `p` of picture `f`: 35 still ones, 20 of a fast pan, 5 of a slow and
/// blurred one, and then a slow one under noise.
fn film(f: i64, p: i64, (x, y): (i64, i64)) -> u8 {
    let side = if p == 0 { 1.0 } else { 2.0 };
    let (at, t) = ((x as f64 * side, y as f64 * side), f as f64);
    let moved = |dx: f64, dy: f64| (at.0 + dx * t, at.1 + dy * t);
    let two = |at, [a, b]: [f64; 2], [m, n]: [i64; 2], share: f64| {
        texture(at, a, m + p) * share + texture(at, b, n + p) * (1.0 - share)
    };
    let tone = match f {
        ..35 => two(at, [5.0, 40.0], [3, 9], 0.6),
        35..55 => texture(moved(31.0, 17.0), 6.0, 5 + p),
        55..60 => two(moved(1.5, 0.7), [12.0, 60.0], [5, 9], 0.5),
        _ => {
            let noise = (random(x, y, 991 * f + p) - 128) * 10 / 128;
            texture(moved(1.5, 0.7), 24.0, 5 + p) + noise as f64
        }
    };
    tone.clamp(0.0, 255.0) as u8
}

#[test]
fn no_picture_comes_late_when_a_scene_costs_far_more_than_the_ones_before() {
    let mut raw = Vec::new();
    for f in 0..76 {
        let luma = (0..180).flat_map(|y| (0..320).map(move |x| (x, y)));
        raw.extend(luma.map(|at| film(f, 0, at)));
        let chroma = (0..90).flat_map(|y| (0..160).map(move |x| (x, y)));
        raw.extend(chroma.flat_map(|at| [1, 2].map(|p| film(f, p, at))));
    }
    let (target, buffer) = (57_600, 115_200);
    let rate = Rate::Bits {
        target,
        most: target,
        buffer,
    };
    let left = |rate| {
        let settings = Settings {
            width: 320,
            height: 180,
            frame_rate: (5, 1),
            rate,
            ..SCENE
        };
        let coded = encoded(settings, 0, 4, &raw).unwrap();
        least(&coded, (target as f64, buffer as f64), 5.0) / buffer as f64
    };
    let (coarsest, least) = (left(SCENE.rate), left(rate));
    println!("{least:.3}, at the coarsest quantiser {coarsest:.3}");
    assert!(coarsest > 0.5);
    assert!(least >= 0.0, "{least:.3}");
}

/// `count` pictures of 320 × 180, their samples by picture, plane and place.
fn clip(count: i64, sample: impl Fn(i64, i64, (i64, i64)) -> u8) -> Vec<u8> {
    let mut raw = Vec::new();
    for f in 0..count {
        let luma = (0..180).flat_map(|y| (0..320).map(move |x| (x, y)));
        raw.extend(luma.map(|at| sample(f, 0, at)));
        let chroma = (0..90).flat_map(|y| (0..160).map(move |x| (x, y)));
        raw.extend(chroma.flat_map(|at| [1, 2].map(|p| sample(f, p, at))));
    }
    raw
}

/// The least a buffer of `buffer` bits, of which `target` come in a second, holds as the pictures
/// `raw` of [`clip`] leave it at five a second, as a share of it.
fn left_of(buffer: u64, target: u64, between: u8, raw: &[u8]) -> f64 {
    let settings = Settings {
        width: 320,
        height: 180,
        frame_rate: (5, 1),
        rate: Rate::Bits {
            target,
            most: target,
            buffer,
        },
        between,
        reconstruction: false,
        sample_aspect_ratio: None,
    };
    let coded = encoded(settings, 0, 4, raw).unwrap();
    least(&coded, (target as f64, buffer as f64), 5.0) / buffer as f64
}

#[test]
fn no_picture_comes_late_as_a_still_one_fades_in() {
    // Each takes a little more than the ones before say, and its rows are coded ever coarser: what
    // they would have taken at the picture's own quantiser has to be known all the same.
    let raw = clip(90, |f, p, (x, y)| {
        let side = if p == 0 { 1.0 } else { 2.0 };
        let tone = texture((x as f64 * side, y as f64 * side), 5.0, 3 + p);
        (tone * (f as f64 / 50.0).min(1.0)) as u8
    });
    let least = left_of(28_800, 28_800, 3, &raw);
    println!("{least:.3}");
    assert!(least >= 0.0, "{least:.3}");
}

#[test]
fn no_picture_comes_late_in_a_long_hard_scene_with_a_small_buffer() {
    // Every picture of a fast pan costs the same, so what is spent on the first isn't there later.
    let raw = clip(120, |f, p, (x, y)| {
        if f < 20 {
            return random(x, y, 7 * f + p) as u8;
        }
        let (side, t) = (if p == 0 { 1.0 } else { 2.0 }, f as f64);
        let at = (x as f64 * side + 31.0 * t, y as f64 * side + 17.0 * t);
        texture(at, 6.0, 5 + p) as u8
    });
    for (buffer, target) in [(14_000, 28_800), (16_800, 33_600)] {
        let least = left_of(buffer, target, 0, &raw);
        println!("{buffer} at {target}: {least:.3}");
        assert!(least >= 0.0, "{buffer} at {target}: {least:.3}");
    }
}

#[test]
fn no_picture_comes_late_where_even_the_coarsest_quantiser_takes_too_much() {
    let target = 25_000;
    let rate = Rate::Bits {
        target,
        most: target,
        buffer: 2 * target,
    };
    for (a, b) in [("still", "noise"), ("large", "noise"), ("noise", "large")] {
        let raw = [scene(a, 0..50), scene(b, 50..100)].concat();
        let left = |rate| {
            let coded = encoded(Settings { rate, ..SCENE }, 100, 4, &raw).unwrap();
            least(&coded, (2.5e4, 5e4), 25.0) / 5e4
        };
        let (coarsest, least) = (left(SCENE.rate), left(rate));
        println!("{a} then {b}: {least:.2}, at the coarsest quantiser {coarsest:.2}");
        assert!(coarsest < 0.0);
        assert!(least >= 0.0, "{a} then {b}: {least:.2}");
    }
}

#[test]
fn an_easy_scene_after_a_hard_one_soon_has_the_rate_again() {
    // Noise takes more than this even at the coarsest quantiser.
    let target = 40_000;
    let rate = Rate::Bits {
        target,
        most: target,
        buffer: 2 * target,
    };
    let raw = [scene("noise", 0..100), scene("pan", 0..150)].concat();
    let seconds = |rate| -> Vec<f64> {
        let coded = encoded(Settings { rate, ..SCENE }, 0, 4, &raw).unwrap();
        let second = |n: u64| {
            let of = coded.iter().filter(|c| c.number / 25 == n);
            of.map(|c| 8 * c.data.len() as u64).sum::<u64>() as f64 / target as f64
        };
        (0..10).map(second).collect()
    };
    let (coarsest, seconds) = (seconds(SCENE.rate), seconds(rate));
    println!("{seconds:.2?}, at the coarsest quantiser {coarsest:.2?}");
    assert!(coarsest[..4].iter().all(|&s| s > 1.0));
    assert!(seconds[7..].iter().all(|&s| s > 0.7), "{seconds:.2?}");
}

#[test]
fn what_opens_a_stream_is_taken_to_be_one_scene_of_many() {
    // Texture that moves by other than whole samples: fine under a little noise, and coarse.
    let first = |target: u64, cell: f64, noise: i64| {
        let raw = clip(50, |f, p, (x, y)| {
            let at = (x as f64 + 1.3 * f as f64, y as f64 + 0.7 * f as f64);
            let noise = (random(x, y, 991 * f + p) - 128) * noise / 128;
            (texture(at, cell, 3 + p) + noise as f64).clamp(0.0, 255.0) as u8
        });
        let settings = Settings {
            width: 320,
            height: 180,
            rate: Rate::Bits {
                target,
                most: target,
                buffer: 2 * target,
            },
            ..SCENE
        };
        let coded = encoded(settings, 0, 4, &raw).unwrap();
        let bits: usize = coded.iter().map(|c| 8 * c.data.len()).sum();
        bits as f64 / target as f64
    };
    // A hard one borrows from those to come in its two seconds, and an easy one leaves them some.
    let (hard, easy) = (first(800_000, 6.0, 16), first(200_000, 40.0, 0));
    assert!(hard > 2.25, "{hard:.3}");
    assert!(easy < 1.85, "{easy:.3}");
}

#[test]
fn a_long_hard_scene_leaves_no_debt_for_the_next_to_pay() {
    // Twelve seconds of noise, for which the buffer may fill at three times the rate, go far past
    // what the rate allows. Ten seconds of a pan after it can't make up for that, and shouldn't.
    let target = 20_000;
    let rate = Rate::Bits {
        target,
        most: 3 * target,
        buffer: 3 * target,
    };
    let raw = [scene("noise", 0..300), scene("pan", 0..250)].concat();
    let coded = encoded(Settings { rate, ..SCENE }, 0, 4, &raw).unwrap();
    let share = |seconds: std::ops::Range<u64>| {
        let pictures = 25 * seconds.start..25 * seconds.end;
        let of = coded.iter().filter(|c| pictures.contains(&c.number));
        let bits: usize = of.map(|c| 8 * c.data.len()).sum();
        bits as f64 / (target * (seconds.end - seconds.start)) as f64
    };
    let (hard, easy) = (share(0..12), share(14..22));
    println!("{hard:.2} of the rate, then {easy:.2}");
    assert!(hard > 1.5, "{hard:.2}");
    assert!(easy > 0.7, "{easy:.2}");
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
    // of its samples' bits at five a second, and a quarter at 172 of the largest: more than the
    // coarsest quantiser takes, but not by half. More pictures a second than 172 need level 6
    // (A.3), where a picture may take half.
    for (width, height, fps, share) in [
        (64, 48, 5, 2),
        (176, 144, 5, 2),
        (352, 288, 5, 2),
        (352, 288, 172, 4),
        (352, 288, 272, 2),
    ] {
        for qp in [0, 30] {
            let settings = Settings {
                width,
                height,
                frame_rate: (fps, 1),
                rate: Rate::Quantiser(qp),
                between: 1,
                reconstruction: false,
                sample_aspect_ratio: None,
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

/// The least a buffer of `buffer` bits, of which `target` come in a second, holds as a stream of
/// `count` pictures leaves it, `rate` a second and with `between` B pictures in a row, as a share
/// of it. Their samples are given by picture, plane and place, those of chroma where they lie in
/// luma.
fn left_by(
    (width, height): (u32, u32),
    (rate, between, count): (u32, u8, i64),
    (target, buffer): (u64, u64),
    sample: impl Fn(i64, i64, (i64, i64)) -> f64,
) -> f64 {
    let mut raw = Vec::new();
    let (w, h) = (i64::from(width), i64::from(height));
    for f in 0..count {
        let luma = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
        raw.extend(luma.map(|at| sample(f, 0, at) as u8));
        let chroma = (0..h / 2).flat_map(|y| (0..w / 2).map(move |x| (2 * x, 2 * y)));
        raw.extend(chroma.flat_map(|at| [1, 2].map(|p| sample(f, p, at) as u8)));
    }
    let settings = Settings {
        width,
        height,
        frame_rate: (rate, 1),
        rate: Rate::Bits {
            target,
            most: target,
            buffer,
        },
        between,
        reconstruction: false,
        sample_aspect_ratio: None,
    };
    let coded = encoded(settings, 0, 4, &raw).unwrap();
    least(&coded, (target as f64, buffer as f64), f64::from(rate)) / buffer as f64
}

#[test]
fn no_picture_comes_late_where_the_one_before_ran_out_of_bits() {
    let place = |(x, y): (i64, i64)| (x as f64, y as f64);
    // A still picture that fades in is mended from the top down, by as much as each picture may
    // take. Its rows start on the left, before those above are where the bits go.
    let fade = |f: i64, p, at| texture(place(at), 5.0, 3 + p) * (f as f64 / 50.0).min(1.0);
    let still = |f, p, at| match f {
        0 => texture(place(at), 16.0, p),
        _ => fade(f, p, at),
    };
    // Another blur in every picture, then a slow pan under noise.
    let noisy = |f, p, (x, y): (i64, i64)| {
        let (at, t) = (place((x, y)), f as f64);
        if f < 10 {
            return texture(at, 60.0, f + p);
        }
        let side = if p == 0 { 1 } else { 2 };
        let noise = (random(x / side, y / side, 991 * f + p) - 128) * 10 / 128;
        let tone = texture((at.0 + 1.5 * t, at.1 + 0.7 * t), 24.0, 5 + p);
        (tone + noise as f64).clamp(0.0, 255.0)
    };
    let least = [
        left_by((320, 180), (25, 0, 70), (288_000, 115_200), noisy),
        left_by((320, 180), (5, 3, 122), (57_600, 57_600), still),
        left_by((480, 270), (1, 0, 90), (25_920, 103_680), fade),
    ];
    println!("{least:.3?}");
    assert!(least.iter().all(|&l| l >= 0.0), "{least:.3?}");
}

#[test]
fn no_picture_comes_late_when_every_picture_is_a_new_one_with_a_small_buffer() {
    let new = |f, p, (x, y): (i64, i64), cell| texture((x as f64, y as f64), cell, f + p);
    // After a slow pan, which the pictures before the change leave the buffer low for.
    let after_a_pan = |f, p, (x, y): (i64, i64)| {
        if f >= 40 {
            return new(f, p, (x, y), 24.0);
        }
        let t = f as f64;
        let at = (x as f64 + 1.5 * t, y as f64 + 0.7 * t);
        texture(at, 12.0, 5 + p) * 0.5 + texture(at, 60.0, 9 + p) * 0.5
    };
    let from_the_start = |f, p, at| new(f, p, at, 60.0);
    let least = [
        left_by((320, 180), (25, 0, 60), (60_000, 6_000), after_a_pan),
        left_by((176, 144), (25, 0, 20), (24_750, 2_970), from_the_start),
    ];
    println!("{least:.3?}");
    assert!(least.iter().all(|&l| l >= 0.0), "{least:.3?}");
}

#[test]
fn a_picture_padded_for_its_bins_decodes_and_keeps_to_its_level() {
    // A fine texture at the finest quantiser has long prefixes that take next to no bits.
    let (width, height) = (352, 288);
    let mut raw = Vec::new();
    for f in 0..6 {
        let sample =
            |p: i64, x: i64, y: i64| texture(((x + 3 * f) as f64, y as f64), 2.0, 5 + p) as u8;
        raw.extend((0..height * width).map(|i| sample(0, i % width, i / width)));
        raw.extend((0..height * width / 2).map(|i| {
            let (x, y) = (i % width / 2, i / width);
            sample(1 + i % 2, 2 * x, 2 * y)
        }));
    }
    let settings = Settings {
        width: width as u32,
        height: height as u32,
        frame_rate: (5, 1),
        rate: Rate::Quantiser(0),
        between: 0,
        reconstruction: true,
        sample_aspect_ratio: None,
    };
    let coded = encoded(settings, 0, 3, &raw).unwrap();
    // The level of this size and rate allows half of the samples' bits.
    let most = raw.len() / 6 / 2;
    let sizes: Vec<usize> = coded.iter().map(|c| c.data.len()).collect();
    assert!(sizes.iter().all(|&size| size <= most), "{sizes:?}, {most}");
    let padded = |c: &Coded| c.data.ends_with(&[0, 0, 3, 0, 0, 3]);
    assert!(coded.iter().any(padded), "none was padded");
    let mut decoder = pieria_h264::Decoder::new(&pieria_core::Limits::default());
    let mut frames = Vec::new();
    let mut sink = |f: &pieria_h264::Frame<'_>| {
        frames.extend_from_slice(f.data);
        Ok(())
    };
    let stream: Vec<u8> = coded.iter().flat_map(|c| c.data.clone()).collect();
    for unit in pieria_headers::nal::annex_b(&stream) {
        decoder.push(unit, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    assert!(frames == common::shown(&coded), "the decoder differs");
}

/// Black and white by turns, sample by sample, in every plane of `count` pictures: levels so large
/// that a picture is padded by a good part of its size at most quantisers.
fn checkerboard((width, height): (u32, u32), count: u32) -> Vec<u8> {
    let plane = |w: u32, h: u32, step: u32| {
        let at = (0..h).flat_map(move |y| (0..w).map(move |x| (x / step, y)));
        at.map(|(x, y)| if (x + y) % 2 == 1 { 255 } else { 0 })
    };
    let one = plane(width, height, 1).chain(plane(width, height / 2, 2));
    one.collect::<Vec<u8>>().repeat(count as usize)
}

#[test]
fn no_picture_takes_more_than_its_level_allows_with_its_padding() {
    let mut worst = 0.0;
    for (width, height) in [(176, 144), (352, 288)] {
        let raw = checkerboard((width, height), 4);
        for qp in [0, 8, 12, 16, 20, 22, 26, 30] {
            let settings = Settings {
                width,
                height,
                frame_rate: (5, 1),
                rate: Rate::Quantiser(qp),
                between: 0,
                reconstruction: false,
                sample_aspect_ratio: None,
            };
            let coded = encoded(settings, 0, 3, &raw).unwrap();
            let padded = |c: &Coded| c.data.ends_with(&[0, 0, 3, 0, 0, 3]);
            assert!(coded.iter().any(padded), "none was padded at {qp}");
            // The level of these sizes and this rate allows half of the samples' bits.
            let most = f64::from(width * height * 3 / 4);
            let share = coded.iter().map(|c| c.data.len() as f64 / most);
            let share = share.fold(0.0, f64::max);
            println!("{width}x{height} at {qp}: {share:.3}");
            worst = f64::max(worst, share);
        }
    }
    assert!(worst <= 1.0, "{worst:.3}");
}

#[test]
fn no_picture_of_few_rows_takes_more_than_its_level_allows() {
    // Six rows: the last is begun before much is known of the others. At quantisers as fine as
    // these a step coarser saves little.
    let (width, height) = (1280, 96);
    let mut raw = Vec::new();
    for f in 0..8 {
        for (plane, step) in [(0, 1), (1, 2)] {
            let at = (0..height as i64 / step).flat_map(|y| (0..width as i64).map(move |x| (x, y)));
            raw.extend(at.map(|(x, y)| {
                let (x, y, p) = (step * (x / step), step * y, plane * (1 + x % 2));
                texture(((x + 31 * f) as f64, (y + 17 * f) as f64), 8.0, 5 + p) as u8
            }));
        }
    }
    // A step saves little of the bins of black and white by turns too, at any quantiser.
    for (qp, width, raw) in [(0, width, raw), (18, 960, checkerboard((960, height), 3))] {
        // Its level allows a quarter of the samples' bits.
        let most = f64::from(width * height * 3 / 8);
        let settings = Settings {
            width,
            height,
            frame_rate: (170, 1),
            rate: Rate::Quantiser(qp),
            between: 3,
            reconstruction: false,
            sample_aspect_ratio: None,
        };
        let coded = encoded(settings, 0, 4, &raw).unwrap();
        let share = coded.iter().map(|c| c.data.len() as f64 / most);
        let share = share.fold(0.0, f64::max);
        println!("{share:.3}");
        assert!(share <= 1.0, "{share:.3} at {qp}");
    }
}

#[test]
fn black_and_white_beside_grey_takes_no_more_than_its_level_allows() {
    // The left quarter is grey: every row takes little until all are at the dear part.
    let (width, height) = (1280, 720);
    let mut raw = checkerboard((width, height), 1);
    for row in raw.chunks_mut(width as usize) {
        row[..width as usize / 4].fill(128);
    }
    let settings = Settings {
        width,
        height,
        frame_rate: (60, 1),
        rate: Rate::Quantiser(0),
        between: 0,
        reconstruction: false,
        sample_aspect_ratio: None,
    };
    let coded = encoded(settings, 0, 4, &raw).unwrap();
    // Its level allows a quarter of the samples' bits.
    let most = f64::from(width * height * 3 / 8);
    let share = coded[0].data.len() as f64 / most;
    println!("{share:.3}");
    assert!(share <= 1.0, "{share:.3}");
}

#[test]
fn no_picture_comes_late_for_the_padding_of_small_levels() {
    // Of an 8x8 block a small level in the last place says 63 times that there is none before it.
    for tone in [8, 16, 24] {
        let raw: Vec<u8> = checkerboard((640, 360), 12)
            .iter()
            .map(|&s| if s > 0 { 128 + tone } else { 128 - tone })
            .collect();
        let (most, buffer) = (1_725_000, 207_000);
        let settings = Settings {
            width: 640,
            height: 360,
            frame_rate: (25, 1),
            rate: Rate::Bits {
                target: most,
                most,
                buffer,
            },
            between: 0,
            reconstruction: false,
            sample_aspect_ratio: None,
        };
        let coded = encoded(settings, 0, 4, &raw).unwrap();
        let left = least(&coded, (most as f64, buffer as f64), 25.0) / buffer as f64;
        println!("{left:.4}");
        assert!(left >= 0.0, "{left:.4} at {tone}");
    }
}

#[test]
fn no_picture_comes_late_for_its_padding() {
    // A smooth picture, then black and white by turns, which change places in every picture.
    let (width, height, rate) = (352, 96, 24);
    let mut raw = Vec::new();
    for f in 0..40 {
        let sample = |x: u32, y: u32| match f {
            0..18 => ((x + 2 * y) / 4) as u8,
            _ => 255 * ((x + y + f) % 2) as u8,
        };
        raw.extend((0..height).flat_map(|y| (0..width).map(move |x| sample(x, y))));
        raw.extend((0..height / 2).flat_map(|y| (0..width).map(move |x| sample(x / 2, y))));
    }
    let (most, buffer) = (5_544_000, 231_001);
    let settings = Settings {
        width,
        height,
        frame_rate: (rate, 1),
        rate: Rate::Bits {
            target: 1_108_800,
            most,
            buffer,
        },
        between: 3,
        reconstruction: false,
        sample_aspect_ratio: None,
    };
    let coded = encoded(settings, 0, 4, &raw).unwrap();
    let left = least(&coded, (most as f64, buffer as f64), rate.into()) / buffer as f64;
    println!("{left:.4}");
    assert!(left >= 0.0, "{left:.4}");
}
