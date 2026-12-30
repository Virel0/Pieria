//! Streams held to a bit rate: they decode to the encoder's reconstruction on any number of
//! threads, new scenes start with key pictures, more bits asked for are more bits and less
//! error, and a decoder's buffer, modelled from the pictures' sizes, doesn't run empty on
//! pictures the look ahead can tell the cost of.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{decoded, encoded, joined, moving};
use pieria_core::{Error, Limits, Threads};
use pieria_hevcenc::{Coded, Frame, Rate, Settings, encode};

fn settings(size: [u32; 2], depth: u8, [target, most, buffer]: [u64; 3]) -> Settings {
    Settings {
        width: size[0],
        height: size[1],
        bit_depth: depth,
        frame_rate: (25, 1),
        rate: Rate::Bits {
            target,
            most,
            buffer,
        },
        between: 3,
        reconstruction: true,
        sample_aspect_ratio: None,
    }
}

/// The least a decoder's buffer holds over `coded`, in bits: it takes in `most` bits a second
/// up to `buffer`, starts nine tenths full, and gives up each picture's bits as it is decoded,
/// in the order coded (ITU-T H.265, annex C, for a stream of a constant frame rate).
fn least_held(coded: &[Coded], [most, buffer]: [u64; 2], fps: f64) -> f64 {
    let (mut held, mut least) = (0.9 * buffer as f64, f64::MAX);
    for c in coded {
        held -= 8.0 * c.data.len() as f64;
        least = least.min(held);
        held = (held.max(0.0) + most as f64 / fps).min(buffer as f64);
    }
    least
}

#[test]
fn streams_held_to_a_rate_decode_as_reconstructed_on_any_number_of_threads() {
    let cases = [
        ("pan", [96, 64], 8, 40_000),
        ("cuts", [96, 64], 8, 120_000),
        ("noise", [64, 48], 8, 30_000),
        ("parts", [72, 136], 10, 80_000),
    ];
    for (kind, size, depth, target) in cases {
        let s = settings(size, depth, [target, 2 * target, 2 * target]);
        let raw = moving(kind, size, depth, 14);
        let coded = encoded(s, 6, 1, &raw).unwrap();
        assert_eq!(coded.len(), 14);
        let (stream, frames) = joined(&coded);
        assert!(
            decoded(&stream) == frames,
            "{kind}: Pieria's decoder differs"
        );
        for threads in [2, 7] {
            assert!(
                encoded(s, 6, threads, &raw).unwrap() == coded,
                "{kind} on {threads}"
            );
        }
    }
}

#[test]
fn a_new_scene_starts_with_a_key_picture() {
    // `cuts` shows another scene every five pictures.
    let s = settings([96, 64], 8, [100_000, 100_000, 200_000]);
    let raw = moving("cuts", [96, 64], 8, 16);
    let coded = encoded(s, 0, 2, &raw).unwrap();
    for c in &coded {
        assert_eq!(c.key, c.number % 5 == 0, "picture {}", c.number);
    }
    // A scene that moves on has the one it starts with.
    let coded = encoded(s, 0, 2, &moving("pan", [96, 64], 8, 12)).unwrap();
    assert_eq!(coded.iter().filter(|c| c.key).count(), 1);
}

#[test]
fn the_encoder_says_which_picture_given_is_a_key_picture() {
    let s = settings([96, 64], 8, [100_000, 100_000, 200_000]);
    let raw = moving("cuts", [96, 64], 8, 16);
    let (mut keys, each) = (Vec::new(), 96 * 64 * 3 / 2);
    encode(s, Threads::new(2), &Limits::default(), |encoder| {
        for (n, frame) in raw.chunks(each).enumerate() {
            let (y, uv) = frame.split_at(96 * 64);
            encoder.push(&Frame { y, uv }, n == 7)?;
            keys.push(encoder.key());
        }
        encoder.finish()
    })
    .unwrap();
    // The new scenes' first pictures, and the one asked for.
    let of = |n: usize| n.is_multiple_of(5) || n == 7;
    assert_eq!(keys, (0..16).map(of).collect::<Vec<bool>>());
}

#[test]
fn more_bits_asked_for_are_more_bits_and_less_error() {
    let raw = moving("parts", [176, 144], 8, 24);
    let mut last = (0, u64::MAX);
    for target in [60_000, 150_000, 400_000] {
        let s = settings([176, 144], 8, [target, target, 2 * target]);
        let coded = encoded(s, 0, 3, &raw).unwrap();
        let (stream, frames) = joined(&coded);
        let squares = |(&a, &b): (&u8, &u8)| u64::from(a.abs_diff(b)).pow(2);
        let error: u64 = raw.iter().zip(&frames.concat()).map(squares).sum();
        assert!(
            stream.len() > last.0 && error < last.1,
            "{target} bits a second"
        );
        last = (stream.len(), error);
        // The buffer of two seconds doesn't run empty.
        let least = least_held(&coded, [target, 2 * target], 25.0);
        assert!(least >= 0.0, "{target} bits a second: {least} bits short");
    }
}

/// `frames` pictures of 176x144 that are hard on a buffer: `cut` between two scenes every five
/// pictures, `fade` to black and back, `black`, or `noise`.
fn hard(kind: &str, depth: u8, frames: i64) -> Vec<u8> {
    let size = [176, 144];
    let bytes = if depth > 8 { 2 } else { 1 };
    let each = 176 * 144 * 3 / 2 * bytes;
    match kind {
        "cut" => moving("cuts", size, depth, frames),
        "noise" => moving("noise", size, depth, frames),
        "black" => {
            let dark = moving("still", size, depth, 1);
            let black: Vec<u8> = dark
                .iter()
                .map(|_| if depth > 8 { 4 } else { 16 })
                .collect();
            black.repeat(frames as usize)
        }
        _ => {
            // Each picture's samples brought towards nothing, most in the middle of the clip.
            let mut raw = moving("pan", size, depth, frames);
            for (f, picture) in raw.chunks_mut(each).enumerate() {
                let far = (2 * f as i64 - frames).unsigned_abs() as u32;
                let keep = far * 256 / frames as u32;
                for sample in picture.chunks_mut(bytes) {
                    if let [low, high] = sample {
                        let v = u32::from(u16::from_le_bytes([*low, *high])) * keep / 256;
                        [*low, *high] = ((v as u16) & 0xFFC0).to_le_bytes();
                    } else if let [v] = sample {
                        *v = (u32::from(*v) * keep / 256) as u8;
                    }
                }
            }
            raw
        }
    }
}

#[test]
fn a_decoders_buffer_never_runs_empty() {
    // 100 kbit/s with a buffer of two seconds: far under what noise takes at any quantiser,
    // and what a new scene every fifth of a second does.
    let rate = [100_000, 100_000, 200_000];
    for depth in [8, 10] {
        for kind in ["cut", "fade", "black", "noise"] {
            let s = settings([176, 144], depth, rate);
            let coded = encoded(s, 0, 4, &hard(kind, depth, 30)).unwrap();
            assert_eq!(coded.len(), 30);
            let least = least_held(&coded, [rate[1], rate[2]], 25.0);
            assert!(least >= 0.0, "{kind} at {depth} bits: {least} bits short");
            let (stream, frames) = joined(&coded);
            assert!(decoded(&stream) == frames, "{kind} at {depth} bits");
        }
        // Noise after a still scene, which the rate control can't tell the bits of from what
        // came before: without quantisers of their own for the coding tree blocks the buffer
        // came 40 to 90 kbit short on each of these.
        let rates = [
            (8, [400_000, 400_000, 800_000]),
            (12, [1_000_000, 1_000_000, 500_000]),
            (4, [300_000, 300_000, 150_000]),
        ];
        for (still, rate) in rates {
            let mut raw = moving("still", [176, 144], depth, still);
            raw.extend(moving("noise", [176, 144], depth, 30 - still));
            let coded = encoded(settings([176, 144], depth, rate), 0, 4, &raw).unwrap();
            let least = least_held(&coded, [rate[1], rate[2]], 25.0);
            assert!(
                least >= 0.0,
                "noise after {still} still at {depth} bits: {least} short"
            );
            let (stream, frames) = joined(&coded);
            assert!(
                decoded(&stream) == frames,
                "noise after {still} still at {depth} bits"
            );
        }
    }
}

#[test]
fn rates_that_make_no_sense_are_refused() {
    let limits = Limits::default();
    for rate in [
        [0, 1, 1],
        [2, 1, 1],
        [1, 1, 0],
        [1, 1 << 41, 1],
        [1, 1, 1 << 41],
    ] {
        let wrong = encode(
            settings([64, 48], 8, rate),
            Threads::new(1),
            &limits,
            |_| Ok(()),
        );
        assert!(matches!(wrong, Err(Error::Invalid { .. })), "{rate:?}");
    }
    encode(
        settings([64, 48], 8, [1, 1, 1]),
        Threads::new(1),
        &limits,
        |_| Ok(()),
    )
    .unwrap();
}

#[test]
fn a_key_picture_amid_a_scene_is_as_good_as_the_pictures_around_it() {
    // The control took the bits of a key picture with nothing known after it for those of every
    // picture to come, and coded it and the ones after it at the coarsest quantisers.
    let size = [176, 144];
    let raw = moving("pan", size, 8, 48);
    let s = settings(size, 8, [150_000, 150_000, 300_000]);
    let coded = encoded(s, 24, 3, &raw).unwrap();
    let (_, frames) = joined(&coded);
    let error = |n: usize| {
        let each = frames[n].len();
        let pairs = raw[n * each..].iter().zip(&frames[n]);
        pairs
            .map(|(&a, &b)| u64::from(a.abs_diff(b)).pow(2))
            .sum::<u64>()
    };
    let before: u64 = (12..24).map(error).sum();
    let after: u64 = (24..36).map(error).sum();
    assert!(coded.iter().any(|c| c.key && c.number == 24));
    assert!(2 * after < 3 * before, "{before} {after}");
}

#[test]
fn a_rate_is_spent_on_easy_pictures_too() {
    // A pan at an eighth of its contrast, as dark pictures of HDR10 are. With 10 for the rate
    // control's finest quantiser these took 0.48 and 0.31 of their rates.
    let size = [176, 144];
    for (depth, target) in [(8, 100_000), (10, 100_000)] {
        let mut raw = moving("pan", size, depth, 200);
        if depth == 8 {
            raw.iter_mut().for_each(|v| *v = 60 + *v / 8);
        } else {
            for v in raw.as_chunks_mut::<2>().0 {
                let ten = u16::from_le_bytes(*v) >> 6;
                *v = ((240 + ten / 8) << 6).to_le_bytes();
            }
        }
        let s = settings(size, depth, [target, target, 2 * target]);
        let coded = encoded(s, 100, 4, &raw).unwrap();
        let bits: usize = coded.iter().map(|c| 8 * c.data.len()).sum();
        let share = bits as f64 / (8 * target) as f64;
        assert!((0.85..1.15).contains(&share), "{depth} bits: {share}");
        let least = least_held(&coded, [target, 2 * target], 25.0);
        assert!(least >= 0.0, "{depth} bits: {least} bits short");
        let (stream, frames) = joined(&coded);
        assert!(decoded(&stream) == frames, "{depth} bits");
    }
}

/// The squares of what `rate` loses of `raw`, 176x144 at 8 bits, and the stream's bytes.
fn lost(raw: &[u8], rate: Rate) -> (u64, usize) {
    let s = Settings {
        rate,
        ..settings([176, 144], 8, [1, 1, 1])
    };
    let (stream, frames) = joined(&encoded(s, 0, 3, raw).unwrap());
    let squares = |(&a, &b): (&u8, &u8)| u64::from(a.abs_diff(b)).pow(2);
    let error = raw.iter().zip(&frames.concat()).map(squares).sum();
    (error, stream.len())
}

/// `raw` as it fades to black over all its pictures, of `each` bytes.
fn fading(mut raw: Vec<u8>, each: usize) -> Vec<u8> {
    let count = (raw.len() / each) as u32;
    for (n, frame) in raw.chunks_mut(each).enumerate() {
        let keep = |v: u8| (u32::from(v) * (count - n as u32) / count) as u8;
        frame.iter_mut().for_each(|v| *v = keep(*v));
    }
    raw
}

#[test]
fn a_rate_takes_fewer_bits_than_a_quantiser_that_loses_as_much() {
    // A fade, which takes fewer bits predicted by weights, and with levels chosen by their cost.
    // It took 1.29 times the quantiser's bits without either.
    let each = 176 * 144 * 3 / 2;
    let raw = fading(moving("pan", [176, 144], 8, 48), each);
    let target = 200_000;
    let (error, bytes) = lost(
        &raw,
        Rate::Bits {
            target,
            most: 2 * target,
            buffer: 4 * target,
        },
    );
    // The coarsest quantiser that loses no more, between one that does and one that doesn't.
    let (mut finer, mut coarser, mut others) = (0, 51, 0);
    while coarser - finer > 1 {
        let qp = (finer + coarser) / 2;
        let (loses, size) = lost(&raw, Rate::Quantiser(qp));
        if loses <= error {
            (finer, others) = (qp, size);
        } else {
            coarser = qp;
        }
    }
    assert!(bytes < others, "{bytes} against {others}");
}

#[test]
fn blocks_past_a_pictures_bits_are_predicted_from_the_right_place() {
    // A dark shape before a bright sky, moving two samples a picture, at a rate that leaves the
    // last blocks of the pictures after the first without levels.
    let [w, h] = [192usize, 128];
    let mut raw = Vec::new();
    for f in 0..24 {
        for (y, x) in (0..h).flat_map(|y| (0..w).map(move |x| (y, x + 2 * f))) {
            let edge = 60 + x * 37 % 101 / 9 + x / 6 % 40;
            let dark = 20 + (x * 7 + y * 13) % 11;
            raw.push(if y > edge { dark } else { 200 + y / 8 } as u8);
        }
        raw.extend(vec![128; w * h / 2]);
    }
    let s = settings([w as u32, h as u32], 8, [20_000, 20_000, 40_000]);
    let (_, frames) = joined(&encoded(s, 0, 3, &raw).unwrap());
    // The mean squared error of the worst block of 64 of any picture: 715 where such a block
    // took the first neighbour's vector, however wrong.
    let squares = |(from, to): (&[u8], &Vec<u8>), block: usize| -> u64 {
        let first = block / 3 * 64 * w + block % 3 * 64;
        let lines = (0..64).flat_map(|y| (0..64).map(move |x| first + y * w + x));
        lines
            .map(|at| u64::from(from[at].abs_diff(to[at])).pow(2))
            .sum()
    };
    let pictures = raw.chunks(w * h * 3 / 2).zip(&frames);
    let worst = pictures.flat_map(|pair| (0..6).map(move |block| squares(pair, block) >> 12));
    let worst = worst.max().unwrap();
    assert!(worst < 200, "{worst}");
}
