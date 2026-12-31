//! Times the scaler on made pictures with each instruction set the processor has:
//!
//!     cargo run --release --features twins --example speed -- 1920x1080 1280x720 8 200
//!
//! prints the milliseconds a picture takes, the twins' first and then shared among threads as jobs
//! share it; with `matrix`, `pq` or `coded` as a
//! fifth word, for pictures taken from BT.601's matrix to BT.709's, or tone-mapped from PQ, as Y'CbCr
//! or as Dolby Vision's profile 5 codes them.

#![allow(clippy::print_stdout, clippy::unwrap_used, reason = "a benchmark")]

use std::time::Instant;

use pieria_core::{Limits, Threads};
use pieria_scale::{Coding, Colour, Filter, Matrix, Scaler, Settings, Transfer, twins};

/// A public stream's numbers, as `docs/observations/dolby-vision-profile-5.md` has them.
const CODING: Coding = Coding {
    zeros: [0.0, 0.5, 0.5],
    signals: [
        [1.0, 0.0975, 0.2052],
        [1.0, -0.1139, 0.1332],
        [1.0, 0.0326, -0.6769],
    ],
    light: [
        [3.44, -2.51, 0.07],
        [-0.79, 1.98, -0.19],
        [-0.03, -0.1, 1.13],
    ],
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, depth, count, rest @ ..] = args.as_slice() else {
        println!("speed INPUT OUTPUT 8|10|12 PICTURES [matrix|pq|coded]");
        return;
    };
    let matrix = |kr, kb| Matrix { kr, kb };
    let colour = match rest {
        [] => Colour::Keep,
        [pq] if pq == "pq" || pq == "coded" => Colour::ToneMap {
            transfer: Transfer::Pq,
            range: [0.005, 1000.0],
            target: 203.0,
        },
        _ => Colour::Matrix {
            from: matrix(0.299, 0.114),
            to: matrix(0.2126, 0.0722),
        },
    };
    let size = |text: &str| {
        let (w, h) = text.split_once('x').unwrap();
        [w, h].map(|side| side.parse::<u32>().unwrap())
    };
    let settings = Settings {
        input: size(input),
        output: size(output),
        depth: depth.parse().unwrap(),
        full_range: false,
        siting: [[0.0, 0.5]; 2],
        filter: Filter::Bicubic,
        colour,
    };
    let [w, h] = settings.input;
    let samples = w * h + 2 * w.div_ceil(2) * h.div_ceil(2);
    let bytes = samples * if settings.depth > 8 { 2 } else { 1 };
    let picture: Vec<u8> = (0..bytes)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let count: u32 = count.parse().unwrap();
    let limits = Limits::default();
    let mut scalers = twins::scalers(&settings, &limits).unwrap();
    scalers.push(Scaler::threaded(&settings, Threads::default(), &limits).unwrap());
    for mut scaler in scalers {
        if rest.iter().any(|word| word == "coded") {
            scaler.code(&CODING).unwrap();
        }
        let mut out = Vec::new();
        let start = Instant::now();
        for _ in 0..count {
            scaler.picture(&picture, &mut out).unwrap();
        }
        let each = start.elapsed().as_secs_f64() * 1000.0 / f64::from(count);
        println!("{each:.3} ms");
    }
}
