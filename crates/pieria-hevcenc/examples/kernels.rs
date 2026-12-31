//! Times the encoder's inner loops:
//! `cargo run --release -p pieria-hevcenc --features kernels --example kernels`.
//!
//! Prints the nanoseconds a call takes, the least of twenty runs.

use std::hint::black_box;
use std::io::{self, Write};
use std::time::Instant;

use pieria_hevcenc::kernels;

/// Runs of a kernel that are timed, and in each how often it is called.
const RUNS: usize = 20;
const ROUNDS: usize = 20_000;

fn time(name: &str, mut call: impl FnMut()) -> io::Result<()> {
    let runs = (0..RUNS).map(|_| {
        let start = Instant::now();
        for _ in 0..ROUNDS {
            call();
        }
        start.elapsed().as_nanos() as f64 / ROUNDS as f64
    });
    let least = runs.fold(f64::MAX, f64::min);
    writeln!(io::stdout().lock(), "{name:40}{least:8.1}")
}

/// `count` samples that differ.
fn samples(seed: u32, count: usize) -> Vec<u8> {
    let mut s = seed;
    let mut next = || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 24) as u8
    };
    (0..count).map(|_| next()).collect()
}

/// Interpolation of whole blocks with each instruction set.
fn blocks() -> io::Result<()> {
    let filters = [
        ("luma", [-1, 4, -11, 40, 40, -11, 4, -1]),
        ("chroma", [0, 0, -4, 36, 36, -4, 0, 0]),
    ];
    for (name, taps) in filters {
        for width in [4, 8, 16, 32, 64] {
            let long = width + 16;
            let bytes = samples(5, long * (width + 7));
            let lines: Vec<&[u8]> = bytes.chunks_exact(long).collect();
            let words = bytes.iter().map(|&v| i16::from(v) * 60 - 7000);
            let words: Vec<i16> = words.take(width * (width + 7)).collect();
            let deep: Vec<u16> = bytes.iter().map(|&v| u16::from(v) * 4).collect();
            let deep: Vec<&[u16]> = deep.chunks_exact(long).collect();
            let mut out = vec![0i16; width * width];
            for at in kernels::sets() {
                time(&format!("{name} across {width}x{width} {at:?}"), || {
                    kernels::across_block(at, black_box(&lines), black_box(&taps), width, &mut out);
                })?;
                time(&format!("{name} down {width}x{width} {at:?}"), || {
                    kernels::down_block(at, black_box(&lines), black_box(&taps), width, &mut out);
                })?;
                time(
                    &format!("{name} deep across {width}x{width} {at:?}"),
                    || {
                        kernels::across_deep(
                            at,
                            black_box(&deep),
                            black_box(&taps),
                            width,
                            &mut out,
                        );
                    },
                )?;
                time(&format!("{name} deep down {width}x{width} {at:?}"), || {
                    kernels::down_deep(at, black_box(&deep), black_box(&taps), width, &mut out);
                })?;
                time(&format!("{name} down again {width}x{width} {at:?}"), || {
                    kernels::down_again(at, black_box(&words), black_box(&taps), width, &mut out);
                })?;
            }
        }
    }
    Ok(())
}

/// Sums over blocks with each instruction set.
fn sums() -> io::Result<()> {
    for n in [8, 16, 32, 64] {
        let (source, other) = (samples(11, n * n), samples(12, (n + 2) * (n + 2)));
        let plane: Vec<u16> = other.iter().map(|&v| u16::from(v)).collect();
        let deep: Vec<u16> = source.iter().map(|&v| u16::from(v) << 2).collect();
        for at in kernels::sets() {
            time(&format!("left {n} {at:?}"), || {
                let means = [&plane[..], plane.get(1..).unwrap_or_default()];
                black_box(kernels::left(at, black_box(&source), means, n + 2, n));
            })?;
            time(&format!("squares {n} {at:?}"), || {
                black_box(kernels::squares(at, black_box(&source), &plane, n));
            })?;
            time(&format!("sad block {n} {at:?}"), || {
                let blocks = [black_box(&source[..]), &other];
                black_box(kernels::sad_block(at, blocks, [n, n + 2], [n, n], u64::MAX));
            })?;
            time(&format!("deep squares {n} {at:?}"), || {
                black_box(kernels::squares_deep(at, black_box(&deep), &plane, n));
            })?;
            time(&format!("deep sad block {n} {at:?}"), || {
                let blocks = [black_box(&deep[..]), &plane];
                black_box(kernels::sad_deep(at, blocks, [n, n + 2], [n, n], u64::MAX));
            })?;
        }
    }
    Ok(())
}

/// The sample adaptive offset of a line and turning blocks with each instruction set.
fn lines() -> io::Result<()> {
    let [source, line, a, b] = [21, 22, 23, 24].map(|seed| samples(seed, 64));
    let mut out = [0; 64];
    for at in kernels::sets() {
        time(&format!("sorted 64 {at:?}"), || {
            black_box(kernels::sorted(at, black_box(&source), &line, [&a, &b]));
        })?;
        time(&format!("offset 64 {at:?}"), || {
            kernels::offset(at, black_box(&line), [&a, &b], [3, 1, -1, -3], &mut out);
        })?;
        let sub = [[3, -1, 1, 0], [1, 0, 0, 0], [-1, 0, 0, 0], [0; 4]];
        time(&format!("gathered {at:?}"), || {
            black_box(kernels::gathered(at, black_box(sub.each_ref()), 0));
        })?;
        for n in [8, 16, 32] {
            let mut block = vec![1u16; n * n];
            time(&format!("turn {n} {at:?}"), || {
                kernels::turn(at, n, black_box(&mut block));
            })?;
        }
    }
    Ok(())
}

/// Levels of a residual and the way back, with each instruction set.
fn levels() -> io::Result<()> {
    let bytes = samples(7, 4096);
    for n in [4, 8, 16, 32] {
        // Noise of about 2 and 6 a sample, at quantiser 28.
        for spread in [8, 24] {
            let noise = bytes
                .iter()
                .map(|&v| i16::from(v % spread) - i16::from(spread) / 2);
            let residual: Vec<i16> = noise.take(n * n).collect();
            let bits = 14 + 4 + 7 - n.ilog2();
            let (mut block, mut scratch) = (residual.clone(), vec![0i16; n * n]);
            for at in kernels::sets() {
                time(&format!("levels {n} of {spread} {at:?}"), || {
                    block.copy_from_slice(&residual);
                    let step = [16384, (171 << bits) >> 10, bits];
                    black_box(kernels::levels(
                        at,
                        (n, 8),
                        step,
                        black_box(&mut block),
                        &mut scratch,
                    ));
                })?;
            }
        }
        for corner in [1, 2, 4, n] {
            let coefficients: Vec<i16> = (0..n * n)
                .map(|i| i16::from(i % n < corner && i / n < corner) * 50)
                .collect();
            let (mut block, mut scratch) = (coefficients.clone(), vec![0i16; n * n]);
            for at in kernels::sets() {
                time(&format!("inverse {n} of {corner} {at:?}"), || {
                    block.copy_from_slice(&coefficients);
                    kernels::inverse_at(at, black_box((n, 8)), black_box(&mut block), &mut scratch);
                })?;
            }
        }
        let mut block = vec![0i16; n * n];
        for at in kernels::sets() {
            time(&format!("scale {n} {at:?}"), || {
                block.fill(1);
                kernels::scale(at, black_box((64, 0, 4)), black_box(&mut block));
            })?;
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let taps = [-1, 4, -11, 40, 40, -11, 4, -1];
    for width in [8, 16, 32, 64] {
        let line = samples(1, width + 7);
        let lines: Vec<Vec<u8>> = (0..8).map(|k| samples(k, width)).collect();
        let lines: [&[u8]; 8] = std::array::from_fn(|k| lines.get(k).map_or(&[][..], |l| l));
        let wide: Vec<Vec<i16>> = lines
            .iter()
            .map(|l| l.iter().map(|&v| i16::from(v) * 60 - 7000).collect())
            .collect();
        let wide: [&[i16]; 8] = std::array::from_fn(|k| wide.get(k).map_or(&[][..], |l| l));
        let mut out = vec![0i16; width];
        time(&format!("across {width}"), || {
            kernels::across(black_box(&line), black_box(&taps), &mut out);
        })?;
        time(&format!("down {width}"), || {
            kernels::down(black_box(&lines), black_box(&taps), &mut out);
        })?;
        time(&format!("down_wide {width}"), || {
            kernels::down_wide(black_box(&wide), black_box(&taps), &mut out);
        })?;
        let (a, b) = (samples(3, width * width), samples(4, width * width));
        time(&format!("sad {width}"), || {
            black_box(kernels::sad(black_box(&a), &b, width));
        })?;
        let residual: Vec<i16> = a
            .iter()
            .zip(&b)
            .map(|(&a, &b)| i16::from(a) - i16::from(b))
            .collect();
        time(&format!("satd {width}"), || {
            black_box(kernels::satd(black_box(&residual), width));
        })?;
        if width <= 32 {
            let mut scratch = vec![0i16; width * width];
            let mut block = residual.clone();
            time(&format!("forward {width}"), || {
                block.copy_from_slice(&residual);
                kernels::forward(width, black_box(&mut block), &mut scratch);
            })?;
            let levels: Vec<i16> = (0..width * width)
                .map(|i| {
                    if i % width < 4 && i / width < 4 {
                        50
                    } else {
                        0
                    }
                })
                .collect();
            time(&format!("inverse {width}"), || {
                block.copy_from_slice(&levels);
                kernels::inverse(width, black_box(&mut block), &mut scratch);
            })?;
        }
    }
    sums()?;
    lines()?;
    levels()?;
    blocks()?;
    let block: [[i16; 8]; 8] =
        std::array::from_fn(|y| std::array::from_fn(|x| ((x * 37 + y * 91) % 511) as i16 - 255));
    let bytes = samples(9, 128);
    let (first, second) = bytes.split_at(64);
    for at in kernels::sets() {
        time(&format!("hadamard {at:?}"), || {
            black_box(kernels::hadamard(at, black_box(&block)));
        })?;
        let from: Vec<i16> = (0..1024).map(|i| (i * 1021 % 511) as i16 - 255).collect();
        let mut to = vec![0i16; 1024];
        for n in [8, 16, 32] {
            time(&format!("along {n} {at:?}"), || {
                kernels::along(at, n, 4, black_box(&from), &mut to);
            })?;
        }
        for n in [8, 16, 32] {
            let mut block = vec![0i16; n * n];
            time(&format!("forward {n} {at:?}"), || {
                block.copy_from_slice(from.get(..n * n).unwrap_or_default());
                kernels::forward_at(at, n, black_box(&mut block), &mut to);
            })?;
        }
        time(&format!("apart 64 {at:?}"), || {
            black_box(kernels::apart(at, black_box(first), second));
        })?;
    }
    Ok(())
}
