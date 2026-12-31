use super::{along, along_twin, down, down_twin};
use crate::simd::taps::plain;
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

/// Both passes over a block of `w` × `h` cut from `samples`, `stride` to a row, at every
/// level against the twins, and the twins against the passes on the same samples in 16
/// bits.
fn both_passes_agree(
    samples: &[u8],
    stride: usize,
    (w, h): (usize, usize),
    taps: (&[i16; 8], &[i16; 8]),
) {
    let rows = h + 7;
    let mut first = vec![-2; w * rows];
    along_twin((samples, stride), (w, rows), taps.0, &mut first);
    let mut second = vec![9; w * h];
    down_twin(&first, (w, h), taps.1, &mut second);
    for at in levels() {
        let mut v = vec![-1; w * rows];
        along(at, (samples, stride), (w, rows), taps.0, &mut v);
        assert_eq!(v, first, "along {w} x {rows} {taps:?} {at:?}");
        let mut v = vec![7; w * h];
        down(at, &first, (w, h), taps.1, &mut v);
        assert_eq!(v, second, "down {w} x {h} {taps:?} {at:?}");
    }
    let wide: Vec<u16> = samples.iter().map(|&s| u16::from(s)).collect();
    let mut first16 = vec![0; w * rows];
    crate::simd::taps::along_twin((&wide, stride), (w, rows), taps.0, &mut first16);
    assert_eq!(first16, first);
    let mut second16 = vec![0; w * h];
    crate::simd::taps::down_twin(&first, (w, h), taps.1, 255, &mut second16);
    assert!(
        second16
            .iter()
            .zip(&second)
            .all(|(&a, &b)| a == u16::from(b))
    );
}

#[test]
fn every_filter_and_block_of_bytes_equals_the_twins_and_the_passes_in_16_bits() {
    let mut rng = Lcg(31);
    // Under Miri, which runs this hundreds of times slower, fewer blocks and positions.
    let blocks: &[(usize, usize)] = match cfg!(miri) {
        true => &[(4, 4), (8, 8), (16, 4)],
        false => &[
            (4, 4),
            (8, 8),
            (16, 8),
            (16, 16),
            (32, 32),
            (64, 64),
            (64, 65),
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
                for ends in [false, true] {
                    // A row that ends with the window, and rows with more after it.
                    let stride = w + 7 + rng.next(9) as usize * rng.next(2) as usize;
                    let s: Vec<u8> = (0..stride * (h + 7))
                        .map(|_| match ends {
                            false => rng.next(256) as u8,
                            true => 255 * rng.next(2) as u8,
                        })
                        .collect();
                    both_passes_agree(&s, stride, (w, h), taps);
                }
            }
        }
    }
}

#[test]
fn the_largest_sums_of_bytes_stay_in_range_and_other_taps_go_to_the_twins() {
    let sets: [[i16; 8]; 7] = [
        [0, 128, 128, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, -128, -128, 0],
        [0, 42, -44, 42, -42, 44, -42, 0],
        [0, 130, -128, 0, 0, 0, 0, 0],
        [2, 0, 0, 126, 0, 0, 0, 0],
        [0, 0, -256, 0, 0, 0, 0, 0],
        [0, 0, 0, 254, -2, 0, 0, 0],
    ];
    for taps in &sets {
        for sign in [1i16, -1] {
            for w in [4, 8, 16] {
                let stride = w + 9;
                let s: Vec<u8> = (0..stride * 15)
                    .map(|i| 255 * u8::from(taps[(i % stride) % 8] * sign > 0))
                    .collect();
                both_passes_agree(&s, stride, (w, 8), (taps, taps));
            }
        }
    }
}

#[test]
fn blocks_of_bytes_the_slices_do_not_hold_are_left_alone() {
    let taps = taps_of(0, 5);
    for at in levels() {
        let mut out = vec![5i16; 64];
        // One sample short for the last row, a row shorter than the window, a short output.
        along(at, (&[9; 8 * 20 - 6], 20), (8, 8), &taps, &mut out);
        along(at, (&[9; 400], 14), (8, 8), &taps, &mut out);
        along(at, (&[9; 400], 20), (8, 9), &taps, &mut out);
        assert!(out.iter().all(|&v| v == 5));
        let mut out = vec![5u8; 64];
        down(at, &[9; 8 * 15 - 1], (8, 8), &taps, &mut out);
        down(at, &[9; 8 * 16], (8, 9), &taps, &mut out);
        assert!(out.iter().all(|&v| v == 5));
    }
}

#[test]
fn blocks_of_bytes_equal_the_twins_with_the_wider_instructions_left_alone() {
    // On a processor with AVX2 the levels reach its code for widths of 16 and more; held
    // to SSE4.1, the same blocks go through that code too. Widths that take both, rows
    // that end with the window and rows with more after it.
    let mut rng = Lcg(77);
    let blocks: &[(usize, usize)] = match cfg!(miri) {
        true => &[(16, 4)],
        false => &[(8, 8), (16, 4), (16, 16), (32, 8), (48, 5), (64, 64)],
    };
    for &(w, h) in blocks {
        for phase in (1..16).step_by(if cfg!(miri) { 9 } else { 2 }) {
            let taps = (&taps_of(4, phase), &taps_of(0, 16 - phase));
            for ends in [false, true] {
                let stride = w + 7 + rng.next(9) as usize * rng.next(2) as usize;
                let s: Vec<u8> = (0..stride * (h + 7))
                    .map(|_| match ends {
                        false => rng.next(256) as u8,
                        true => 255 * rng.next(2) as u8,
                    })
                    .collect();
                both_passes_agree(&s, stride, (w, h), taps);
                narrowly(|| both_passes_agree(&s, stride, (w, h), taps));
            }
        }
    }
}
