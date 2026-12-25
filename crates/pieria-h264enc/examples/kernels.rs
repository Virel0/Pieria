//! Times the encoder's vector code beside its twins (`docs/decisions/simd.md`):
//! `cargo run --release -p pieria-h264enc --features twins --example kernels`.
//!
//! Prints the nanoseconds a call takes with each instruction set the processor has, the
//! twins' first, the least of twenty runs.

use std::hint::black_box;
use std::io::{self, Write};
use std::time::Instant;

use pieria_h264enc::twins::{self, Set};

/// Runs of a kernel that are timed, and in each how often it goes through its inputs.
const RUNS: usize = 20;
const ROUNDS: usize = 300;

fn time<T>(name: &str, inputs: &[T], call: impl Fn(Set, &T)) -> io::Result<()> {
    let each = twins::sets().into_iter().map(|at| {
        let runs = (0..RUNS).map(|_| {
            let start = Instant::now();
            for _ in 0..ROUNDS {
                inputs.iter().for_each(|input| call(at, black_box(input)));
            }
            start.elapsed().as_nanos() as f64 / (ROUNDS * inputs.len()) as f64
        });
        format!("{:8.1}", runs.fold(f64::MAX, f64::min))
    });
    let each = each.collect::<Vec<_>>().join(" ");
    writeln!(io::stdout().lock(), "{name:16}{each}")
}

fn blocks<const W: usize, const H: usize>(seed: u32) -> Vec<[[u8; W]; H]> {
    let mut s = seed;
    let mut next = || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 24) as u8
    };
    let mut block = || std::array::from_fn(|_| std::array::from_fn(|_| next()));
    (0..64).map(|_| block()).collect()
}

type Block<const W: usize, const H: usize> = [[u8; W]; H];

/// Pairs of blocks of samples.
fn pairs<const W: usize, const H: usize>() -> Vec<(Block<W, H>, Block<W, H>)> {
    blocks(1).into_iter().zip(blocks(2)).collect()
}

fn residuals<const N: usize>() -> Vec<[[i16; N]; N]> {
    let rows = |b: [[u8; N]; N]| b.map(|row| row.map(|s| i16::from(s) - 128));
    blocks::<N, N>(4).into_iter().map(rows).collect()
}

fn measures<const W: usize, const H: usize>() -> io::Result<()> {
    let pairs = pairs::<W, H>();
    time(&format!("sad {W}x{H}"), &pairs, |at, (a, b)| {
        black_box(twins::sad(at, a, b));
    })?;
    time(&format!("satd {W}x{H}"), &pairs, |at, (a, b)| {
        black_box(twins::satd(at, a, b));
    })?;
    time(&format!("satd_8x8 {W}x{H}"), &pairs, |at, (a, b)| {
        black_box(twins::satd_8x8(at, a, b));
    })
}

fn main() -> io::Result<()> {
    measures::<16, 16>()?;
    measures::<8, 8>()?;
    time("satd_4x4", &pairs(), |at, (a, b)| {
        black_box(twins::satd_4x4(at, a, b));
    })?;
    for size in [(16, 16), (8, 8)] {
        let name = format!("halves {}x{}", size.0, size.1);
        time(&name, &blocks(3), |at, lines| {
            black_box(twins::halves(at, lines, size));
        })?;
    }
    time("forward_4x4", &residuals(), |at, r| {
        black_box(twins::forward_4x4(at, r));
    })?;
    time("forward_8x8", &residuals(), |at, r| {
        black_box(twins::forward_8x8(at, r));
    })?;
    let rounding = (1 << 17, 19);
    time("levels 4x4", &[[1234; 16]; 16], |at, w| {
        black_box(twins::levels(at, w, &[8192; 16], rounding));
    })?;
    time("levels 8x8", &[[1234; 64]; 16], |at, w| {
        black_box(twins::levels(at, w, &[8192; 64], rounding));
    })
}
