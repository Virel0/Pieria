use super::{along, along_twin, down, down_twin, part, part_twin, plain};
use crate::simd::plain::{filter_columns, filter_rows};
use crate::simd::{levels, narrowly};
use crate::tables::SUBPEL_FILTERS;

/// Numbers from a fixed seed, 0 to `below - 1`.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, below: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % below
    }
}

/// The taps of filter `filter` at `phase`.
fn taps_of(filter: usize, phase: usize) -> [i16; 8] {
    std::array::from_fn(|t| SUBPEL_FILTERS[(filter * 16 + phase) * 8 + t])
}

/// Both passes over blocks of `w` × `h` cut from `samples`, `stride` to a row, at every level
/// against the twins, and the twins against the filters on samples of 32 bits.
fn both_passes_agree(
    samples: &[u16],
    stride: usize,
    (w, h): (usize, usize),
    taps: (&[i16; 8], &[i16; 8]),
    narrow: bool,
) {
    let rows = h + 7;
    let max = if narrow { 255 } else { 1023 };
    let mut first = vec![-2; w * rows];
    along_twin((samples, stride), (w, rows), taps.0, &mut first);
    let mut second = vec![9; w * h];
    down_twin(&first, (w, h), taps.1, max, &mut second);
    for at in levels() {
        let mut v = vec![-1; w * rows];
        along(at, (samples, stride), (w, rows), taps.0, narrow, &mut v);
        assert_eq!(v, first, "along {w} x {rows} {taps:?} {at:?}");
        let mut v = vec![7; w * h];
        down(at, &first, (w, h), taps.1, max, &mut v);
        assert_eq!(v, second, "down {w} x {h} {taps:?} {at:?}");
    }
    let window: Vec<i32> = (0..rows)
        .flat_map(|r| &samples[r * stride..r * stride + w + 7])
        .map(|&s| i32::from(s))
        .collect();
    let (across, along) = (taps.0.map(i32::from), taps.1.map(i32::from));
    let mut wide = vec![0; w * rows];
    filter_rows(&window, (w, rows), &across, 3, &mut wide);
    assert!(wide.iter().zip(&first).all(|(&a, &b)| a == i32::from(b)));
    let mut out = vec![0; w * h];
    filter_columns(&wide, (w, h), &along, (11, i32::from(max)), &mut out);
    assert!(out.iter().zip(&second).all(|(&a, &b)| a == i32::from(b)));
}

/// `count` samples up to `max`: any, or only the two ends.
fn samples(rng: &mut Lcg, count: usize, max: u16, ends: bool) -> Vec<u16> {
    let mut one = || match ends {
        false => rng.next(u64::from(max) + 1) as u16,
        true => max * rng.next(2) as u16,
    };
    (0..count).map(|_| one()).collect()
}

#[test]
fn every_filter_and_block_equals_the_twins() {
    let mut rng = Lcg(11);
    // Under Miri, which runs this hundreds of times slower, fewer blocks and positions.
    let blocks: &[(usize, usize)] = match cfg!(miri) {
        true => &[(4, 4), (8, 8)],
        false => &[
            (4, 4),
            (8, 8),
            (16, 8),
            (16, 16),
            (32, 32),
            (64, 64),
            (6, 5),
        ],
    };
    let step = if cfg!(miri) { 7 } else { 1 };
    for &(w, h) in blocks {
        for filter in [0, 4] {
            for phase in (0..16).step_by(step) {
                let taps = (
                    &taps_of(filter, phase),
                    &taps_of(filter, (phase * 5 + 3) % 16),
                );
                assert!(plain(taps.0) && plain(taps.1), "{taps:?}");
                for (narrow, max) in [(true, 255), (false, 1023)] {
                    for ends in [false, true] {
                        let stride = w + 7 + rng.next(9) as usize;
                        let s = samples(&mut rng, stride * (h + 7), max, ends);
                        both_passes_agree(&s, stride, (w, h), taps, narrow);
                    }
                }
            }
        }
    }
}

#[test]
fn a_part_of_two_equals_the_twin() {
    let mut rng = Lcg(23);
    let sides: &[usize] = if cfg!(miri) {
        &[4, 8, 16]
    } else {
        &[4, 8, 16, 32, 64, 6]
    };
    for (&n, phase) in sides
        .iter()
        .flat_map(|n| (0..16).map(move |phase| (n, phase)))
    {
        let filter = if n <= 4 { 4 } else { 0 };
        for (max, ends) in [(255, false), (1023, false), (1023, true)] {
            let s = samples(&mut rng, (n + 7) * (n + 7), max, ends);
            let mut first = vec![0; n * (n + 7)];
            let across = taps_of(filter, rng.next(16) as usize);
            along_twin((&s, n + 7), (n, n + 7), &across, &mut first);
            let taps = taps_of(filter, phase);
            let mut twin = vec![1; n * n];
            part_twin(&first, (n, n), &taps, &mut twin);
            // The sums again one by one, in 32 bits: none is past 16.
            let one = |i: usize| -> i32 {
                let sum: i32 = (0..8)
                    .map(|t| i32::from(first[i + t * n]) * i32::from(taps[t]))
                    .sum();
                (sum + 64) >> 7
            };
            assert!(
                twin.iter()
                    .enumerate()
                    .all(|(i, &v)| i32::from(v) == one(i))
            );
            for at in levels() {
                let mut v = vec![2; n * n];
                part(at, &first, (n, n), &taps, &mut v);
                assert_eq!(v, twin, "{n} {phase} {at:?}");
                v.fill(3);
                narrowly(|| part(at, &first, (n, n), &taps, &mut v));
                assert_eq!(v, twin, "{n} {phase} {at:?} without the wider instructions");
            }
        }
    }
    // An input a value short, or an output, is left alone.
    let mut out = vec![5; 64];
    for at in levels() {
        part(at, &[1; 119], (8, 8), &taps_of(0, 3), &mut out);
        part(at, &[1; 200], (8, 9), &taps_of(0, 3), &mut out);
    }
    assert!(out.iter().all(|&v| v == 5));
}

#[test]
fn the_largest_sums_the_vector_code_takes_stay_in_range() {
    // Taps at the bound of `plain`, and one step past it, where the twins take over; the
    // samples full where a tap is positive, or negative, and none elsewhere.
    let sets: [[i16; 8]; 9] = [
        [0, 128, 128, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, -128, -128, 0],
        [0, 42, -44, 42, -42, 44, -42, 0],
        [0, 130, -128, 0, 0, 0, 0, 0],
        [2, 0, 0, 126, 0, 0, 0, 0],
        [0, 1, 0, 127, 0, 0, 0, 0],
        // Halved into signed bytes, −256 and 254 fit, and 256 doesn't.
        [0, 0, -256, 0, 0, 0, 0, 0],
        [0, 0, 0, 254, -2, 0, 0, 0],
        [0, 256, 0, 0, 0, 0, 0, 0],
    ];
    assert_eq!(
        sets.map(|t| plain(&t)),
        [true, true, true, false, false, false, true, true, false]
    );
    for taps in &sets {
        for sign in [1i16, -1] {
            for (narrow, max) in [(true, 255), (false, 1023)] {
                for w in [4, 8, 16] {
                    let stride = w + 9;
                    let s: Vec<u16> = (0..stride * 15)
                        .map(|i| max * u16::from(taps[(i % stride) % 8] * sign > 0))
                        .collect();
                    both_passes_agree(&s, stride, (w, 8), (taps, taps), narrow);
                }
            }
        }
    }
}

#[test]
fn blocks_the_slices_do_not_hold_are_left_alone() {
    let taps = taps_of(0, 5);
    for at in levels() {
        let mut out = vec![5i16; 64];
        // One sample short for the last row, a row shorter than the window, a short output.
        along(at, (&[9; 8 * 20 - 6], 20), (8, 8), &taps, true, &mut out);
        along(at, (&[9; 400], 14), (8, 8), &taps, true, &mut out);
        along(at, (&[9; 400], 20), (8, 9), &taps, true, &mut out);
        assert!(out.iter().all(|&v| v == 5));
        let mut out = vec![5u16; 64];
        down(at, &[9; 8 * 15 - 1], (8, 8), &taps, 255, &mut out);
        down(at, &[9; 8 * 16], (8, 9), &taps, 255, &mut out);
        assert!(out.iter().all(|&v| v == 5));
    }
}

#[test]
#[ignore = "a timing, run by hand: cargo test --release -p pieria-av1enc taps -- --ignored"]
fn time_both_passes() {
    use std::hint::black_box;
    let mut rng = Lcg(12);
    for n in [4usize, 8, 16, 32, 64] {
        for (narrow, max) in [(true, 255), (false, 1023)] {
            let s = samples(&mut rng, (n + 7) * (n + 7), max, false);
            for at in levels() {
                let (mut first, mut second) = (vec![0; n * (n + 7)], vec![0; n * n]);
                let time = |f: &mut dyn FnMut()| {
                    let start = std::time::Instant::now();
                    (0..4000).for_each(|_| f());
                    start.elapsed().as_nanos() / 4000
                };
                let taps = black_box(taps_of(0, 5));
                let a = time(&mut || {
                    let from = (black_box(&s[..]), n + 7);
                    along(at, from, (n, n + 7), &taps, narrow, &mut first);
                });
                let mut again = |at| {
                    let first = black_box(&first[..]);
                    time(&mut || down(at, first, (n, n), &taps, max, &mut second))
                };
                let d = again(at);
                println!("{at:?} {n} x {n} up to {max}: along {a} ns, down {d} ns");
            }
        }
    }
}

#[test]
fn blocks_equal_the_twins_with_the_wider_instructions_left_alone() {
    // On a processor with AVX2 the levels reach its code for the second pass of widths
    // of 16 and more; held to SSE4.1, the same blocks go through that code too.
    let mut rng = Lcg(606);
    let blocks: &[(usize, usize)] = match cfg!(miri) {
        true => &[(16, 4)],
        false => &[(8, 8), (16, 4), (16, 16), (32, 8), (48, 5), (64, 64)],
    };
    for &(w, h) in blocks {
        for phase in (1..16).step_by(if cfg!(miri) { 9 } else { 3 }) {
            let taps = (&taps_of(0, phase), &taps_of(4, 16 - phase));
            for (narrow, ends) in [(false, false), (false, true), (true, false)] {
                let stride = w + 7 + rng.next(5) as usize;
                let max = if narrow { 255 } else { 1023 };
                let s = samples(&mut rng, stride * (h + 7), max, ends);
                both_passes_agree(&s, stride, (w, h), taps, narrow);
                crate::simd::narrowly(|| both_passes_agree(&s, stride, (w, h), taps, narrow));
            }
        }
    }
}
