use super::{Eight, filter, filter_twin, reach};
use crate::deblock::Strength;
use crate::ec::tests::Lcg;
use crate::simd::levels;

/// How far apart the rows of the test blocks start.
const STRIDE: usize = 21;

/// How many samples a block of eight lines across an edge of `size` takes.
fn held(vertical: bool, size: usize, chroma: bool) -> usize {
    if vertical {
        7 * STRIDE + 2 * Eight::before(size)
    } else {
        (2 * reach(size, chroma) - 1) * STRIDE + 8
    }
}

/// 16 rows of samples of `depth` bits: each of the eight lines of an edge, vertical or
/// not, within `spread` of a level of its own either side of the edge, the two levels
/// `step` apart at most.
fn samples(
    rng: &mut Lcg,
    (vertical, size): (bool, usize),
    depth: u8,
    spread: u32,
    step: u32,
) -> Vec<u16> {
    let max = (1u32 << depth) - 1;
    let edge = if vertical { Eight::before(size) } else { 7 };
    let levels: Vec<(u32, u32)> = (0..STRIDE)
        .map(|_| {
            let near = rng.next() % (max + 1);
            (near, (near + rng.next() % (step + 1)).min(max))
        })
        .collect();
    let mut out = Vec::new();
    for y in 0..16 {
        for x in 0..STRIDE {
            let (line, across) = if vertical { (y, x) } else { (x, y) };
            let (near, far) = levels[line];
            let level = if across < edge { near } else { far };
            out.push((level + rng.next() % (spread + 1)).min(max) as u16);
        }
    }
    out
}

/// The eight lines of an edge in `block`, to be filtered at `size`.
fn eight(block: &mut [u16], vertical: bool, size: usize, chroma: bool) -> Eight<'_> {
    // A horizontal edge lies 7 rows down, so its block starts as far above it as it
    // reads.
    let from = if vertical {
        0
    } else {
        (7 - reach(size, chroma)) * STRIDE
    };
    let len = held(vertical, size, chroma);
    Eight {
        block: &mut block[from..from + len],
        stride: STRIDE,
        vertical,
        size,
        chroma,
    }
}

#[test]
fn eight_lines_in_registers_filter_as_the_twin_does() {
    let mut rng = Lcg(41);
    // How many edges of each size and direction the filter changed, and left alone.
    let (mut changed, mut left) = ([[0usize; 2]; 3], 0);
    for case in 0..if cfg!(miri) { 600 } else { 80_000 } {
        let depth = if case % 2 == 0 { 8 } else { 10 };
        let chroma = rng.next().is_multiple_of(3);
        let vertical = rng.next().is_multiple_of(2);
        let which = rng.next() as usize % 3;
        let size = [4, 8, if chroma { 8 } else { 16 }][which];
        // Mostly near-flat sides a small step apart, so every filter is reached; some
        // rough ones and some of any samples at all.
        let spread = [0, 1, 1, 2, 5, 40, 1023][rng.next() as usize % 7] << (depth - 8);
        let step = [0, 2, 6, 12, 1023][rng.next() as usize % 5] << (depth - 8);
        let mut source = samples(&mut rng, (vertical, size), depth, spread, step);
        if case % 50 == 0 {
            // The extremes: every sample the least or the greatest there is.
            let max = (1u16 << depth) - 1;
            for s in &mut source {
                *s = if rng.next().is_multiple_of(2) { 0 } else { max };
            }
        }
        let st = Strength::new((rng.next() % 64) as u8, (rng.next() % 8) as u8);
        let mut twin = source.clone();
        assert!(filter_twin(
            &mut eight(&mut twin, vertical, size, chroma),
            st,
            depth
        ));
        if twin == source {
            left += 1;
        } else {
            changed[which][usize::from(vertical)] += 1;
        }
        for at in levels() {
            let mut own = source.clone();
            assert!(filter(
                at,
                &mut eight(&mut own, vertical, size, chroma),
                st,
                depth
            ));
            assert_eq!(
                own, twin,
                "case {case} with {at:?}: size {size}, chroma {chroma}, vertical {vertical}, {depth} bits"
            );
        }
    }
    // Every size and direction was both filtered and left alone often.
    let least = if cfg!(miri) { 10 } else { 1_000 };
    assert!(
        left > least && changed.iter().flatten().all(|&n| n > least),
        "{changed:?}, {left}"
    );
}

#[test]
fn lines_filtered_differently_keep_to_their_own_filter() {
    // One register of lines that are left alone, narrowly filtered, widely and at the
    // widest, side by side: each as the twin gives it, and the samples the filter doesn't
    // reach as they were.
    let st = Strength::new(30, 0);
    for case in 0..if cfg!(miri) { 16 } else { 4_000 } {
        let depth = if case % 2 == 0 { 8 } else { 10 };
        let vertical = case % 4 < 2;
        let one = 1u16 << (depth - 8);
        let mut source = vec![0u16; 16 * STRIDE];
        for (i, s) in source.iter_mut().enumerate() {
            let (x, y) = (i % STRIDE, i / STRIDE);
            let (line, across) = if vertical { (y, x) } else { (x, y) };
            // The edge lies 8 samples along a row, or 7 rows down.
            let k = across as isize - if vertical { 8 } else { 7 };
            let base = 100 * one + ((line * 7 + case) % 50) as u16;
            // The far side lies 8 levels up, a step every filter smooths.
            let far = if k < 0 { 0 } else { 8 * one };
            *s = match line % 4 {
                // A step of 200: not filtered.
                0 => base + if k < 0 { 0 } else { 200 * one },
                // Uneven beside the edge: the narrow filter.
                1 => base + far + if k == -2 { 4 * one } else { 0 },
                // Flat to four samples, uneven past them: the eight taps.
                2 => base + far + if (-4..4).contains(&k) { 0 } else { 3 * one },
                // Flat throughout: the sixteen.
                _ => base + far,
            };
        }
        let mut twin = source.clone();
        assert!(filter_twin(
            &mut eight(&mut twin, vertical, 16, false),
            st,
            depth
        ));
        // The first line stays, the others change, and nothing past the eight lines does.
        let lines: Vec<bool> = (0..8)
            .map(|line| {
                (0..14).any(|k| {
                    let i = if vertical {
                        line * STRIDE + 1 + k
                    } else {
                        k * STRIDE + line
                    };
                    twin[i] != source[i]
                })
            })
            .collect();
        assert_eq!(
            lines,
            [false, true, true, true, false, true, true, true],
            "case {case}"
        );
        for at in levels() {
            let mut own = source.clone();
            assert!(filter(
                at,
                &mut eight(&mut own, vertical, 16, false),
                st,
                depth
            ));
            assert_eq!(own, twin, "case {case} with {at:?}");
        }
    }
}

#[test]
fn a_block_cut_short_is_left_alone() {
    let mut rng = Lcg(3);
    let st = Strength::new(40, 0);
    for vertical in [true, false] {
        for (size, chroma) in [(4, false), (8, false), (16, false), (8, true)] {
            let source = samples(&mut rng, (vertical, size), 8, 1, 2);
            let len = held(vertical, size, chroma);
            for short in [1, 3, 8, 9, STRIDE, len] {
                for at in levels() {
                    let mut own = source.clone();
                    let mut e = eight(&mut own, vertical, size, chroma);
                    let block = std::mem::take(&mut e.block);
                    e.block = &mut block[..len - short];
                    assert!(!filter(at, &mut e, st, 8), "{at:?}, {size}, {short} short");
                    assert_eq!(own, source);
                }
            }
        }
    }
}

#[test]
#[ignore = "a timing, run by hand: cargo test --release -p pieria-av1enc simd::deblock -- --ignored --nocapture"]
fn time_eight_lines() {
    use std::time::Instant;
    let mut rng = Lcg(5);
    let st = Strength::new(20, 0);
    for vertical in [true, false] {
        for (name, spread) in [("uneven", 6u32), ("flat", 1), ("rough", 60)] {
            for (size, chroma) in [(4usize, false), (8, false), (16, false), (8, true)] {
                let source = samples(&mut rng, (vertical, size), 8, spread, 0);
                let mut line =
                    format!("vertical {vertical}, {name}, size {size}, chroma {chroma}:");
                for at in levels() {
                    let start = Instant::now();
                    let mut sum = 0usize;
                    let mut own = source.clone();
                    for round in 0..2_000_000 {
                        if round % 64 == 0 {
                            own.copy_from_slice(&source);
                        }
                        let mut e = eight(std::hint::black_box(&mut own), vertical, size, chroma);
                        sum += usize::from(filter(at, &mut e, st, 8));
                    }
                    let each = start.elapsed().as_nanos() as f64 / 2e6;
                    line += &format!(" {at:?} {each:.1} ns ({sum})");
                }
                println!("{line}");
            }
        }
    }
}
