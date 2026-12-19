//! The vector code against its twins on random inputs, bit for bit, at every size the encoder
//! uses and at the edges of the ranges the module's comments give.

use super::{
    Kind, Level, filter_columns_at, filter_columns_twin, filter_rows_at, filter_rows_twin, level,
    levels, matmul_at, matmul_twin, sad_at, sad_twin, sse_at, sse_twin,
};

/// A small deterministic generator (a 64-bit linear congruential one).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        self.0 >> 33
    }

    /// A value from `lo` to `hi`.
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next() % (hi - lo + 1) as u64) as i64
    }
}

#[test]
fn matrix_products_equal_the_twin_bit_for_bit() {
    let mut rng = Lcg(1);
    for n in [1, 2, 3, 4, 8, 16, 32] {
        for _ in 0..20 {
            let a: Vec<f64> = (0..n * n)
                .map(|_| rng.range(-65_536, 65_536) as f64 / 7.0)
                .collect();
            let b: Vec<f64> = (0..n * n)
                .map(|_| rng.range(-1 << 20, 1 << 20) as f64 / 3.0)
                .collect();
            let mut t = vec![2.0; n * n];
            matmul_twin(&a, &b, n, &mut t);
            let bits = |x: &[f64]| x.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
            for at in levels() {
                let mut v = vec![1.0; n * n];
                matmul_at(at, &a, &b, n, &mut v);
                assert_eq!(bits(&v), bits(&t), "n {n} {at:?}");
            }
        }
    }
}

#[test]
fn the_matrix_product_adds_as_a_sum_does() {
    // The forward transform's sums were `Iterator::sum`s: the same order and starting value.
    // Column 1 multiplies by -0.0: sums of negative zeros stay negative from -0.0, and
    // the second row's 1e16 swallows its 0.3 unless added after it.
    let a = [0.1, 0.2, 0.3, 1e16];
    let b = [1.0, -0.0, 1.0, -0.0];
    let mut out = [0.0; 4];
    matmul_twin(&a, &b, 2, &mut out);
    let sums: Vec<f64> = [[0.1, 0.2], [0.3, 1e16]]
        .iter()
        .flat_map(|row| {
            [
                row.iter().map(|x| x * 1.0).sum::<f64>(),
                row.iter().map(|x| x * -0.0).sum::<f64>(),
            ]
        })
        .collect();
    let bits = |x: &[f64]| x.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&out), bits(&sums));
    assert!(out[1].is_sign_negative());
}

#[test]
fn eight_tap_filters_equal_the_twin() {
    let mut rng = Lcg(2);
    for w in [2, 3, 4, 5, 8, 16, 17, 32, 64] {
        for _ in 0..20 {
            let rows = 1 + rng.range(0, 70) as usize;
            let taps: [i32; 8] = std::array::from_fn(|_| rng.range(-128, 128) as i32);
            let window: Vec<i32> = (0..(w + 7) * rows)
                .map(|_| rng.range(0, 1023) as i32)
                .collect();
            let shift = rng.range(1, 16) as u32;
            let mut t = vec![-2; w * rows];
            filter_rows_twin(&window, (w, rows), &taps, shift, &mut t);
            for at in levels() {
                let mut v = vec![-1; w * rows];
                filter_rows_at(at, &window, (w, rows), &taps, shift, &mut v);
                assert_eq!(v, t, "rows, w {w} {at:?}");
            }
            if rows > 7 {
                let h = rows - 7;
                let input: Vec<i32> = (0..w * rows)
                    .map(|_| rng.range(-(1 << 17), 1 << 17) as i32)
                    .collect();
                let max = (1 << rng.range(8, 10)) - 1;
                let mut t = vec![-2; w * h];
                filter_columns_twin(&input, (w, h), &taps, (shift, max), &mut t);
                for at in levels() {
                    let mut v = vec![-1; w * h];
                    filter_columns_at(at, &input, (w, h), &taps, (shift, max), &mut v);
                    assert_eq!(v, t, "columns, w {w} {at:?}");
                }
            }
        }
    }
}

#[test]
fn sums_of_differences_equal_the_twin_up_to_the_sample_range() {
    let mut rng = Lcg(3);
    for n in [0, 1, 3, 4, 7, 8, 15, 64, 1024, 4096, 20_000] {
        let a: Vec<i32> = (0..n).map(|_| rng.range(0, 65_535) as i32).collect();
        let b: Vec<i32> = (0..n).map(|_| rng.range(0, 65_535) as i32).collect();
        // The largest differences, all one way and the other.
        let zeros = vec![0; n];
        let full = vec![65_535; n];
        for at in levels() {
            assert_eq!(sad_at(at, &a, &b), sad_twin(&a, &b), "sad {n} {at:?}");
            assert_eq!(sse_at(at, &a, &b), sse_twin(&a, &b), "sse {n} {at:?}");
            assert_eq!(sad_at(at, &zeros, &full), 65_535 * n as u64);
            assert_eq!(sad_at(at, &full, &zeros), 65_535 * n as u64);
            assert_eq!(sse_at(at, &full, &zeros), 65_535u64 * 65_535 * n as u64);
        }
    }
    // Unequal lengths take the shorter.
    for at in levels() {
        assert_eq!(sad_at(at, &[1, 2, 3], &[0, 0]), 3);
        assert_eq!(sse_at(at, &[1, 2], &[0, 0, 9]), 5);
    }
}

#[test]
#[ignore = "a timing, run by hand: cargo test --release -p pieria-av1enc simd -- --ignored"]
fn time_each_level() {
    use std::time::Instant;
    let mut rng = Lcg(4);
    let n = 32;
    let a: Vec<f64> = (0..n * n).map(|_| rng.range(-512, 512) as f64).collect();
    let b: Vec<f64> = (0..n * n)
        .map(|_| rng.range(-512, 512) as f64 / 9.0)
        .collect();
    let window: Vec<i32> = (0..39 * 39).map(|_| rng.range(0, 1023) as i32).collect();
    let taps = [0, 2, -14, 76, 76, -14, 2, 0];
    let x: Vec<i32> = (0..4096).map(|_| rng.range(0, 1023) as i32).collect();
    let y: Vec<i32> = (0..4096).map(|_| rng.range(0, 1023) as i32).collect();
    let time = |f: &mut dyn FnMut()| {
        let start = Instant::now();
        for _ in 0..2000 {
            f();
        }
        start.elapsed().as_nanos() / 2000
    };
    for at in levels() {
        let mut out = vec![0.0; n * n];
        let m = time(&mut || matmul_at(at, &a, &b, n, &mut out));
        let (mut first, mut second) = (vec![0; 32 * 39], vec![0; 32 * 32]);
        let f = time(&mut || {
            filter_rows_at(at, &window, (32, 39), &taps, 3, &mut first);
            filter_columns_at(at, &first, (32, 32), &taps, (11, 1023), &mut second);
        });
        let mut total = 0;
        let s = time(&mut || total += sad_at(at, &x, &y) + sse_at(at, &x, &y));
        println!("{at:?}: matmul 32 {m} ns, filters 32x32 {f} ns, sad+sse 4096 {s} ns ({total})");
    }
}

#[test]
fn levels_are_the_twins_and_what_detection_found() {
    // A level is the proof its instructions are there: only the twins' and the one detection
    // gave are handed out, and only code that measured faster than its twin has one.
    let all = levels();
    assert_eq!(all.first(), Some(&Level(Kind::Scalar)));
    assert!(all.len() <= 2, "{all:?}");
    let best = level();
    assert_eq!(all.last(), Some(&best));
    #[cfg(target_arch = "aarch64")]
    assert_eq!(
        best.0 == Kind::Neon,
        std::arch::is_aarch64_feature_detected!("neon")
    );
    #[cfg(target_arch = "x86_64")]
    assert_eq!(
        best.0 == Kind::Sse41,
        std::arch::is_x86_feature_detected!("sse4.1")
    );
}

/// Both passes at every level against the twins, for `values` as the window of the first
/// pass and as the input of the second.
fn filters_equal_the_twins(values: &[i32], (w, rows): (usize, usize), taps: &[i32; 8], shift: u32) {
    let mut t = vec![-2; w * rows];
    filter_rows_twin(values, (w, rows), taps, shift, &mut t);
    for at in levels() {
        let mut v = vec![-1; w * rows];
        filter_rows_at(at, values, (w, rows), taps, shift, &mut v);
        assert_eq!(v, t, "rows, w {w} taps {taps:?} {at:?}");
    }
    let h = rows - 7;
    let input = &values[..w * rows];
    for max in [255, 1023] {
        let mut t = vec![-2; w * h];
        filter_columns_twin(input, (w, h), taps, (shift, max), &mut t);
        for at in levels() {
            let mut v = vec![-1; w * h];
            filter_columns_at(at, input, (w, h), taps, (shift, max), &mut v);
            assert_eq!(v, t, "columns, w {w} taps {taps:?} {at:?}");
        }
    }
}

#[test]
fn eight_tap_filters_equal_the_twin_at_the_edges_of_16_bits() {
    // Where x86-64 multiplies 16 bits by 16: values of a signed 16 bits and taps whose
    // magnitudes add up to 2^15, the most it takes, at their extremes and one past them,
    // where it hands over to the twin.
    let mut rng = Lcg(5);
    let tap_sets: [[i32; 8]; 10] = [
        [-32_768, 0, 0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0, 0, 32_767],
        [16_384, -16_384, 0, 0, 0, 0, 0, 0],
        [4096, 4096, 4096, 4096, 4096, 4096, 4096, 4096],
        [-4096, -4096, -4096, -4096, -4096, -4096, -4096, -4096],
        [0, 2, -14, 76, 76, -14, 2, 0],
        // One past: 2^15 + 1 together, and a tap past 16 bits.
        [16_384, -16_385, 0, 0, 0, 0, 0, 0],
        [0, 0, 0, 40_000, 0, 0, 0, 0],
        // A single tap of +2^15: its magnitude fits the sum, the tap itself not 16 bits.
        [32_768, 0, 0, 0, 0, 0, 0, 0],
        [0, 32_768, 0, 0, 0, 0, 0, 0],
    ];
    // Under Miri, which runs this hundreds of times slower, fewer widths and shifts.
    let widths: &[usize] = if cfg!(miri) {
        &[3, 8, 17, 64]
    } else {
        &[3, 4, 5, 6, 7, 8, 12, 17, 32, 64]
    };
    let shifts: &[u32] = if cfg!(miri) {
        &[3, 16]
    } else {
        &[1, 3, 11, 16]
    };
    for &w in widths {
        let rows = 8 + rng.range(0, 9) as usize;
        let count = (w + 7) * rows;
        let random: Vec<i32> = (0..count)
            .map(|_| rng.range(-32_768, 32_767) as i32)
            .collect();
        let mut past = random.clone();
        past[count / 2] = 32_768;
        let mut below = random.clone();
        below[count - 1] = -32_769;
        let samples = [
            vec![32_767; count],
            vec![-32_768; count],
            (0..count)
                .map(|i| if i % 2 == 0 { 32_767 } else { -32_768 })
                .collect(),
            random,
            past,
            below,
        ];
        for values in &samples {
            for taps in &tap_sets {
                for &shift in shifts {
                    filters_equal_the_twins(values, (w, rows), taps, shift);
                }
            }
        }
    }
}

#[test]
fn inter_predictions_two_passes_equal_the_twins_for_every_filter() {
    // Samples of 10 bits through the regular filter and its four-tap form at each of the 16
    // positions, the first pass's results into the second: all within 16 bits.
    use crate::tables::SUBPEL_FILTERS;
    let mut rng = Lcg(6);
    // Under Miri, which runs this hundreds of times slower, the two smallest blocks.
    let blocks: &[(usize, usize)] = if cfg!(miri) {
        &[(0, 8), (4, 4)]
    } else {
        &[(0, 8), (0, 16), (0, 64), (4, 4)]
    };
    for &(filter, w) in blocks {
        for phase in 0..16 {
            let from = (filter * 16 + phase) * 8;
            let taps: [i32; 8] = std::array::from_fn(|t| i32::from(SUBPEL_FILTERS[from + t]));
            let rows = w + 7;
            for extreme in [false, true] {
                let window: Vec<i32> = (0..(w + 7) * rows)
                    .map(|_| match (extreme, rng.range(0, 1)) {
                        (false, _) => rng.range(0, 1023) as i32,
                        (true, 0) => 0,
                        (true, _) => 1023,
                    })
                    .collect();
                let mut first = vec![-2; w * rows];
                filter_rows_twin(&window, (w, rows), &taps, 3, &mut first);
                assert!(first.iter().all(|v| (-32_768..32_768).contains(v)));
                let mut second = vec![-2; w * w];
                filter_columns_twin(&first, (w, w), &taps, (11, 1023), &mut second);
                for at in levels() {
                    let mut v = vec![-1; w * rows];
                    filter_rows_at(at, &window, (w, rows), &taps, 3, &mut v);
                    assert_eq!(v, first, "rows, filter {filter} phase {phase} {at:?}");
                    let mut v = vec![-1; w * w];
                    filter_columns_at(at, &first, (w, w), &taps, (11, 1023), &mut v);
                    assert_eq!(v, second, "columns, filter {filter} phase {phase} {at:?}");
                }
            }
        }
    }
}

#[test]
#[ignore = "a timing, run by hand: cargo test --release -p pieria-av1enc simd -- --ignored"]
fn time_the_filters_with_taps_known_only_at_run_time() {
    // As inter prediction calls them: the taps come from a table by the vector's fraction,
    // so the compiler can't build them into the loop, as it does in `time_each_level`.
    use std::hint::black_box;
    use std::time::Instant;
    let mut rng = Lcg(7);
    for n in [8usize, 16, 32, 64] {
        let rows = n + 7;
        let window: Vec<i32> = (0..(n + 7) * rows)
            .map(|_| rng.range(0, 1023) as i32)
            .collect();
        for at in levels() {
            let (mut first, mut second) = (vec![0; n * rows], vec![0; n * n]);
            let start = Instant::now();
            for _ in 0..2000 {
                let taps = black_box([0, 2, -14, 76, 76, -14, 2, 0]);
                filter_rows_at(at, black_box(&window), (n, rows), &taps, 3, &mut first);
                filter_columns_at(at, &first, (n, n), &taps, (11, 1023), &mut second);
            }
            let each = start.elapsed().as_nanos() / 2000;
            println!("{at:?}: filters {n}x{n} {each} ns ({})", second[0]);
        }
    }
}
