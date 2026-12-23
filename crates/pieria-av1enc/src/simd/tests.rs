//! The vector code against its twins on random inputs, bit for bit, at every size the encoder
//! uses and at the edges of the ranges the module's comments give.

use super::{Kind, Level, level, levels, matmul_at, matmul_twin};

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
#[ignore = "a timing, run by hand: cargo test --release -p pieria-av1enc simd -- --ignored"]
fn time_each_level() {
    use std::time::Instant;
    let mut rng = Lcg(4);
    let n = 32;
    let a: Vec<f64> = (0..n * n).map(|_| rng.range(-512, 512) as f64).collect();
    let b: Vec<f64> = (0..n * n)
        .map(|_| rng.range(-512, 512) as f64 / 9.0)
        .collect();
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
        println!("{at:?}: matmul 32 {m} ns");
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
