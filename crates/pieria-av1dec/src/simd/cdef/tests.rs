//! The filter against its twin, over blocks at random and at the edges of their ranges.

use super::*;
use crate::simd::tests::Random;

/// Filters a block both ways.
fn both<const W: usize, const PRI: bool, const SEC: bool>(
    block: &Block<'_>,
    pri: &Taps<1>,
    sec: &Taps<2>,
) {
    let (mut got, mut want) = ([[0; 8]; 8], [[0; 8]; 8]);
    filter::<W, PRI, SEC>(block, pri, sec, &mut got);
    filter_twin::<W, PRI, SEC>(block, pri, sec, &mut want);
    for (got, want) in got.iter().zip(&want).take(block.height) {
        assert_eq!(
            got[..W],
            want[..W],
            "{W} wide, {PRI} {SEC}, {pri:?} {sec:?}"
        );
    }
}

#[test]
fn a_block_filtered_is_the_twin_s() {
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let stride = 24;
    let rounds = if cfg!(miri) { 12 } else { 4000 };
    for round in 0..rounds {
        let most = [2, 256, 1024][round % 3];
        let lines: Vec<u16> = (0..stride * 14)
            .map(|_| match random.below(8) {
                0 => ABSENT,
                1 => 0,
                2 => most as u16 - 1,
                _ => random.below(most) as u16,
            })
            .collect();
        // The block's own samples are in the frame.
        let mut lines = lines;
        let from = 3 * stride + 8;
        for row in 0..8 {
            for s in &mut lines[from + row * stride..][..8] {
                *s = (*s).min(most as u16 - 1);
            }
        }
        let mut place =
            || (random.below(5) as isize - 2) * stride as isize + random.below(5) as isize - 2;
        let mut pri = Taps {
            places: [[place()], [place()]],
            weights: [[4, 2], [3, 3]][round & 1],
            strength: 0,
            shift: 0,
        };
        let mut sec = Taps {
            places: [[place(), place()], [place(), place()]],
            weights: [2, 1],
            strength: 0,
            shift: 0,
        };
        (pri.strength, pri.shift) = (random.below(61) as u16, random.below(9) as u32);
        (sec.strength, sec.shift) = (random.below(17) as u16, random.below(9) as u32);
        for height in [4, 8] {
            let block = Block {
                lines: &lines,
                stride,
                from,
                height,
            };
            both::<8, true, true>(&block, &pri, &sec);
            both::<8, true, false>(&block, &pri, &sec);
            both::<8, false, true>(&block, &pri, &sec);
            both::<4, true, true>(&block, &pri, &sec);
            both::<4, true, false>(&block, &pri, &sec);
            both::<4, false, true>(&block, &pri, &sec);
        }
    }
}

#[test]
fn an_absent_neighbour_leaves_the_limits_to_the_others() {
    // Every neighbour is 20 below the block's samples, or above, but for one that is absent:
    // the sums go past the neighbours, and the limits hold them there.
    let (stride, from) = (64, 28);
    let pri = Taps {
        places: [[8], [16]],
        weights: [4, 2],
        strength: 60,
        shift: 6,
    };
    let sec = Taps {
        places: [[8, 16], [16, 24]],
        weights: [2, 1],
        strength: 60,
        shift: 6,
    };
    for (own, around) in [(100, 80), (80, 100)] {
        // The columns 24 before the block, and those 24 after it.
        for absent in [4..12, 52..60] {
            let lines: Vec<u16> = (0..stride * 8)
                .map(|i| match i % stride {
                    x if (from..from + 8).contains(&x) => own,
                    x if absent.contains(&x) => ABSENT,
                    _ => around,
                })
                .collect();
            let block = Block {
                lines: &lines,
                stride,
                from,
                height: 8,
            };
            let mut out = [[0; 8]; 8];
            filter::<8, true, true>(&block, &pri, &sec, &mut out);
            assert_eq!(out, [[around; 8]; 8], "8 wide, {own} among {around}");
            both::<8, true, true>(&block, &pri, &sec);
        }
    }
}

#[test]
fn a_block_of_bytes_filtered_is_the_twin_s() {
    fn both<const W: usize, const PRI: bool, const SEC: bool>(
        window: &Window<u8>,
        height: usize,
        pri: &Taps<1>,
        sec: &Taps<2>,
    ) {
        let (mut got, mut want) = ([[0; 8]; 8], [[0; 8]; 8]);
        filter_bytes::<W, PRI, SEC>(window, height, pri, sec, &mut got);
        filter_bytes_twin::<W, PRI, SEC>(window, height, pri, sec, &mut want);
        for (got, want) in got.iter().zip(&want).take(height) {
            assert_eq!(got[..W], want[..W], "{W} by {height}, {pri:?} {sec:?}");
        }
    }
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let rounds = if cfg!(miri) { 12 } else { 4000 };
    for round in 0..rounds {
        let most = [2, 40, 256][round % 3];
        let window = [(); ROWS].map(|()| {
            [(); SIDE].map(|()| match random.below(8) {
                0 => 0,
                1 => 255,
                _ => random.below(most) as u8,
            })
        });
        let mut place =
            || (random.below(5) as isize - 2) * SIDE as isize + random.below(5) as isize - 2;
        let mut pri = Taps {
            places: [[place()], [place()]],
            weights: [[4, 2], [3, 3]][round & 1],
            strength: 0,
            shift: 0,
        };
        let mut sec = Taps {
            places: [[place(), place()], [place(), place()]],
            weights: [2, 1],
            strength: 0,
            shift: 0,
        };
        (pri.strength, pri.shift) = (random.below(16) as u16, random.below(9) as u32);
        (sec.strength, sec.shift) = (random.below(5) as u16, random.below(9) as u32);
        both::<8, true, true>(&window, 8, &pri, &sec);
        both::<8, true, false>(&window, 8, &pri, &sec);
        both::<8, false, true>(&window, 8, &pri, &sec);
        for height in [4, 8] {
            both::<4, true, true>(&window, height, &pri, &sec);
            both::<4, true, false>(&window, height, &pri, &sec);
            both::<4, false, true>(&window, height, &pri, &sec);
        }
    }
}

#[test]
fn a_block_of_each_of_two_windows_is_filtered_as_by_itself() {
    let mut random = Random(0x3c6e_f372_fe94_f82b);
    for _ in 0..if cfg!(miri) { 8 } else { 1000 } {
        let windows = [(); 2]
            .map(|()| [(); ROWS].map(|()| [(); SIDE].map(|()| 100 + random.below(20) as u8)));
        let mut place =
            || (random.below(5) as isize - 2) * SIDE as isize + random.below(5) as isize - 2;
        let [a, b, c, d, e, f] = [(); 6].map(|()| place());
        let pri = Taps {
            places: [[a], [b]],
            weights: [4, 2],
            strength: 1 + random.below(15) as u16,
            shift: random.below(4) as u32,
        };
        let sec = Taps {
            places: [[c, d], [e, f]],
            weights: [2, 1],
            strength: 1 + random.below(4) as u16,
            shift: random.below(5) as u32,
        };
        let (x, pitch) = (REACH + 4 * random.below(16) as usize, 8);
        let mut got = [[0; 64]; 2];
        let [u, v] = got.each_mut().map(|rows| Out { rows, pitch });
        let (mut u, mut v) = (u, v);
        let [a, b] = &windows;
        filter_bytes_of_two::<4, true, true>([a, b], x, 4, &pri, &sec, [&mut u, &mut v]);
        for (window, got) in windows.iter().zip(got) {
            let mut rows = [0; 64];
            let mut out = Out {
                rows: &mut rows[..],
                pitch,
            };
            filter_bytes_at_twin::<4, true, true>(window, x, 4, &pri, &sec, &mut out);
            assert_eq!(got, rows, "{x}, {pri:?} {sec:?}");
        }
    }
}

#[test]
fn a_block_among_samples_that_aren_t_there_is_the_twin_s() {
    fn both<const W: usize, const PRI: bool, const SEC: bool>(
        [window, there]: [&Window<u8>; 2],
        [x, height]: [usize; 2],
        pri: &Taps<1>,
        sec: &Taps<2>,
    ) {
        let pitch = 8;
        let (mut got, mut want) = ([0; 64], [0; 64]);
        let rows = &mut got[..];
        let mut out = Out { rows, pitch };
        filter_bytes_among::<W, PRI, SEC>(window, there, x, height, pri, sec, &mut out);
        let rows = &mut want[..];
        let mut out = Out { rows, pitch };
        filter_bytes_among_twin::<W, PRI, SEC>(window, there, x, height, pri, sec, &mut out);
        assert_eq!(got, want, "{W} by {height}, {pri:?} {sec:?}, {there:?}");
    }
    let mut random = Random(0x510e_527f_ade6_82d1);
    for round in 0..if cfg!(miri) { 12 } else { 4000 } {
        let most = [2, 40, 256][round % 3];
        let window = [(); ROWS].map(|()| [(); SIDE].map(|()| random.below(most) as u8));
        // Any of them may be missing but the block's own.
        let mut there = [(); ROWS].map(|()| [(); SIDE].map(|()| 255 * random.below(2) as u8));
        let own = there.iter_mut().skip(REACH).take(8);
        own.for_each(|row| row[REACH..REACH + 8].fill(255));
        let mut place =
            || (random.below(5) as isize - 2) * SIDE as isize + random.below(5) as isize - 2;
        let [a, b, c, d, e, f] = [(); 6].map(|()| place());
        let pri = Taps {
            places: [[a], [b]],
            weights: [[4, 2], [3, 3]][round & 1],
            strength: random.below(16) as u16,
            shift: random.below(6) as u32,
        };
        let sec = Taps {
            places: [[c, d], [e, f]],
            weights: [2, 1],
            strength: random.below(5) as u16,
            shift: random.below(6) as u32,
        };
        let (windows, x) = ([&window, &there], REACH + 8 * random.below(8) as usize);
        both::<8, true, true>(windows, [x, 8], &pri, &sec);
        both::<8, true, false>(windows, [x, 8], &pri, &sec);
        both::<8, false, true>(windows, [x, 8], &pri, &sec);
        for height in [4, 8] {
            both::<4, true, true>(windows, [x, height], &pri, &sec);
            both::<4, true, false>(windows, [x, height], &pri, &sec);
            both::<4, false, true>(windows, [x, height], &pri, &sec);
        }
    }
}

#[test]
fn the_costs_of_a_block_s_directions_are_the_twin_s() {
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let rounds = if cfg!(miri) { 12 } else { 4000 };
    for round in 0..rounds {
        // The furthest from 128 a sample lies, in the first rounds all of them.
        let rows = [(); 8].map(|()| {
            [(); 8].map(|()| match round {
                0 => -128,
                1 => 127,
                _ => random.below(256) as i16 - 128,
            })
        });
        assert_eq!(costs(&rows), costs_twin(&rows), "{rows:?}");
    }
}

#[test]
fn the_direction_found_in_a_window_is_the_twin_s() {
    let mut random = Random(0xbb67_ae85_84ca_a73b);
    let rounds = if cfg!(miri) { 12 } else { 4000 };
    for round in 0..rounds {
        // Flat windows, whose costs are all as large; ones of two values, some of whose costs
        // are; and any.
        let most = [1, 2, 256][round % 3];
        let base = if most < 3 { random.below(255) as u8 } else { 0 };
        let window =
            [(); ROWS].map(|()| [(); SIDE].map(|()| base.wrapping_add(random.below(most) as u8)));
        let x = random.below(SIDE as u64 - 7) as usize;
        let want = direction_twin(&window, x);
        assert_eq!(direction(&window, x), want, "{x} of {window:?}");
    }
}

#[test]
fn blocks_filtered_across_and_down_at_once_are_the_twin_s() {
    let mut random = Random(0x6a09_e667_f3bc_c908);
    let rounds = if cfg!(miri) { 12 } else { 4000 };
    for round in 0..rounds {
        let most = [2, 40, 256][round % 3];
        let window = [(); ROWS].map(|()| {
            [(); SIDE].map(|()| match random.below(8) {
                0 => 0,
                1 => 255,
                _ => random.below(most) as u8,
            })
        });
        let sec = Taps {
            places: CROSS,
            weights: [2, 1],
            strength: random.below(5) as u16,
            shift: random.below(9) as u32,
        };
        // Every block in the first rounds, so that each sixteen samples follow others.
        let marks = if round < 8 {
            255
        } else {
            random.below(256) as u8
        };
        let pitch = 64 + random.below(9) as usize;
        let (mut got, mut want) = (vec![7; pitch * 8], vec![7; pitch * 8]);
        let mut out = Out {
            rows: &mut got,
            pitch,
        };
        cross_bytes(&window, marks, &sec, &mut out);
        let mut out = Out {
            rows: &mut want,
            pitch,
        };
        cross_bytes_twin(&window, marks, &sec, &mut out);
        assert_eq!(got, want, "blocks {marks:08b}, {sec:?}");
        for b in (0..8).filter(|b| marks >> b & 1 == 0) {
            assert_eq!(
                got[3 * pitch + b * 8..][..8],
                [7; 8],
                "block {b} of {marks:08b}"
            );
        }
    }
}
