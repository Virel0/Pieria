use super::exact;
use super::*;

/// Annex A's saturated mathematical integer-number IDCT, in double precision, a sum within
/// 10^-10 of a half taken as that half (rounded away from zero).
fn reference(block: &[i32; 64]) -> [i32; 64] {
    let c = |u: usize| {
        if u == 0 {
            std::f64::consts::FRAC_1_SQRT_2
        } else {
            1.0
        }
    };
    let basis =
        |u: usize, x: usize| c(u) * (((2 * x + 1) * u) as f64 * std::f64::consts::PI / 16.0).cos();
    let mut out = [0; 64];
    for y in 0..8 {
        for x in 0..8 {
            let mut s = 0.0;
            for v in 0..8 {
                for u in 0..8 {
                    s += f64::from(block[v * 8 + u]) * basis(u, x) * basis(v, y);
                }
            }
            let s: f64 = s / 4.0;
            let whole = s.abs().floor();
            let m = if (s.abs() - whole - 0.5).abs() < 1e-10 {
                whole + 1.0
            } else {
                s.abs().round()
            };
            out[y * 8 + x] = m.copysign(s).clamp(-256.0, 255.0) as i32;
        }
    }
    out
}

/// The forward DCT of `samples`, in double precision, rounded and saturated to [-2048, 2047]
/// as IEEE 1180's procedure makes its test coefficients.
fn forward(samples: &[i32; 64]) -> [i32; 64] {
    let c = |u: usize| {
        if u == 0 {
            std::f64::consts::FRAC_1_SQRT_2
        } else {
            1.0
        }
    };
    let mut out = [0; 64];
    for v in 0..8 {
        for u in 0..8 {
            let mut s = 0.0;
            for y in 0..8 {
                for x in 0..8 {
                    let a = (((2 * x + 1) * u) as f64 * std::f64::consts::PI / 16.0).cos();
                    let b = (((2 * y + 1) * v) as f64 * std::f64::consts::PI / 16.0).cos();
                    s += f64::from(samples[y * 8 + x]) * a * b;
                }
            }
            out[v * 8 + u] = (s * c(u) * c(v) / 4.0).round().clamp(-2048.0, 2047.0) as i32;
        }
    }
    out
}

fn cols_of(block: &[i32; 64]) -> u8 {
    (0..8).fold(0, |m, u| {
        m | (u8::from((0..8).any(|v| block[v * 8 + u] != 0)) << u)
    })
}

fn rows_of(block: &[i32; 64]) -> u8 {
    (0..8).fold(0, |m, v| {
        m | (u8::from(block[v * 8..v * 8 + 8].iter().any(|&c| c != 0)) << v)
    })
}

fn transform(block: &[i32; 64]) -> [i32; 64] {
    let mut out = [0; 64];
    let sum = block.iter().map(|c| c.abs()).sum();
    idct(block, rows_of(block), cols_of(block), sum, &mut out);
    out
}

/// A small linear congruential generator, so the test needs no crate: not IEEE 1180's own
/// generator, but the same procedure (uniform samples in [-low, high], forward transform).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, low: i32, high: i32) -> i32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let span = (high + low + 1) as u64;
        ((self.0 >> 33) % span) as i32 - low
    }
}

/// Runs IEEE 1180's accuracy procedure for one range and sign, 10,000 blocks, and checks its
/// bounds: peak error 1, per-sample mean square error 0.06, overall 0.02, per-sample mean
/// error 0.015, overall 0.0015, and zero in for zero out.
fn accuracy(low: i32, high: i32, sign: i32, seed: u64) {
    let mut rng = Lcg(seed);
    let mut sum = [0i64; 64];
    let mut square = [0i64; 64];
    let blocks = 10_000;
    for _ in 0..blocks {
        let mut samples = [0; 64];
        for s in &mut samples {
            *s = rng.next(low, high) * sign;
        }
        let coefs = forward(&samples);
        let want = reference(&coefs);
        let got = transform(&coefs);
        for i in 0..64 {
            let e = i64::from(got[i] - want[i]);
            assert!(e.abs() <= 1, "peak error {e}");
            sum[i] += e;
            square[i] += e * e;
        }
    }
    let n = blocks as f64;
    for i in 0..64 {
        assert!((square[i] as f64 / n) <= 0.06);
        assert!((sum[i] as f64 / n).abs() <= 0.015);
    }
    assert!((square.iter().sum::<i64>() as f64 / (64.0 * n)) <= 0.02);
    assert!((sum.iter().sum::<i64>() as f64 / (64.0 * n)).abs() <= 0.0015);
}

#[test]
fn meets_ieee_1180_accuracy() {
    for (low, high) in [(256, 255), (5, 5), (300, 300)] {
        for sign in [1, -1] {
            accuracy(low, high, sign, 1180 + low as u64);
        }
    }
    assert_eq!(transform(&[0; 64]), [0; 64]);
}

#[test]
fn matches_the_exact_transform_on_random_coefficients() {
    // Sparse and dense blocks across the coefficient range: single precision keeps every
    // sample of these equal to the real-number transform's rounding.
    let mut rng = Lcg(7);
    for i in 0..20_000 {
        let mut block = [0; 64];
        let count = 1 + i % 64;
        for _ in 0..count {
            let at = rng.next(0, 63) as usize;
            block[at] = rng.next(2048, 2047) >> (i % 9);
        }
        assert_eq!(transform(&block), reference(&block), "block {block:?}");
    }
}

#[test]
fn takes_the_short_ways_exactly() {
    // Blocks with coefficients only in the top row, only in the left column, or only in the
    // corners, which the transform computes in shorter ways.
    let mut rng = Lcg(11);
    for i in 0..20_000 {
        let mut block = [0; 64];
        for _ in 0..1 + i % 8 {
            let k = rng.next(0, 7) as usize;
            let at = match i % 3 {
                0 => k,
                1 => k * 8,
                _ => [0, 7, 56, 63][k % 4],
            };
            block[at] = rng.next(2048, 2047) >> (i % 11);
        }
        assert_eq!(transform(&block), reference(&block), "block {block:?}");
    }
}

#[test]
fn adds_a_lone_corner_exactly() {
    // Coefficients in the top rows and mismatch control's ±1 at (7, 7) alone in its row.
    let mut rng = Lcg(13);
    for i in 0..20_000 {
        let mut block = [0; 64];
        for _ in 0..1 + i % 12 {
            let at = rng.next(0, 55) as usize % (8 + i % 48);
            block[at] = rng.next(300, 300) >> (i % 7);
        }
        block[63] = if i % 2 == 0 { 1 } else { -1 };
        assert_eq!(transform(&block), reference(&block), "block {block:?}");
    }
}

#[test]
fn rounds_exact_halves_away_from_zero() {
    // A lone coefficient at (4, 4), or one at (0, 4) beside the DC term, gives samples that are
    // exact multiples of 1/8, halves among them.
    for f in [-484, -4, 4, 12, 484, 2044] {
        let mut block = [0; 64];
        block[36] = f;
        assert_eq!(transform(&block), reference(&block), "F(4, 4) = {f}");
        let mut block = [0; 64];
        block[0] = 8;
        block[4] = f;
        assert_eq!(transform(&block), reference(&block), "F(0, 4) = {f}");
    }
    // F(2, 2) = F(6, 6) sums to a quarter of F at (0, 0), irrational basis values cancelling.
    let mut block = [0; 64];
    block[18] = 2;
    block[54] = 2;
    assert_eq!(transform(&block), reference(&block));
}

#[test]
fn meets_annex_a_on_its_dc_blocks() {
    // Annex A's set F: DC from -2048 to 2047, with 1 at (7, 7) where the DC is even. The
    // transform must be within 1 of the reference; this one equals it.
    for i in 0..4096 {
        let mut block = [0; 64];
        block[0] = i - 2048;
        block[63] = i32::from(block[0] % 2 == 0);
        assert_eq!(transform(&block), reference(&block), "DC {}", block[0]);
        block[63] = -block[63];
        assert_eq!(transform(&block), reference(&block), "DC {}", block[0]);
    }
}

#[test]
fn rounds_a_sum_a_hair_below_a_half_down() {
    // Sample (0, 0) of this block is 0.49999999999972..., within 10^-12 of a half without
    // being one: double precision can't tell, the exact computation rounds it down.
    let mut block = [0; 64];
    block[..8].copy_from_slice(&[-61, 101, -128, -10, 0, -4, 182, 31]);
    assert_eq!(transform(&block)[0], 0);
    assert_eq!(exact::sample(&block, 0, 0), 0);
}

#[test]
fn exact_samples_agree_with_double_precision_away_from_halves() {
    let mut rng = Lcg(17);
    for i in 0..2_000 {
        let mut block = [0; 64];
        for _ in 0..1 + i % 40 {
            block[rng.next(0, 63) as usize] = rng.next(2048, 2047) >> (i % 9);
        }
        let want = reference(&block);
        for (at, &w) in want.iter().enumerate() {
            assert_eq!(
                exact::sample(&block, at % 8, at / 8),
                w,
                "block {block:?} at {at}"
            );
        }
    }
    // Exact halves round away from zero.
    let mut block = [0; 64];
    block[36] = -484;
    assert_eq!(exact::sample(&block, 0, 0), -61);
    block[36] = 4;
    assert_eq!(exact::sample(&block, 0, 0), 1);
}

#[test]
fn basis_products_are_the_cosines_they_stand_for() {
    let c = |j: usize| (j as f64 * std::f64::consts::PI / 16.0).cos();
    let k = |u: usize, x: usize| {
        let cu = if u == 0 {
            std::f64::consts::FRAC_1_SQRT_2
        } else {
            1.0
        };
        0.5 * cu * (((2 * x + 1) * u) as f64 * std::f64::consts::PI / 16.0).cos()
    };
    for (u, v, x, y) in (0..4096).map(|i| (i % 8, i / 8 % 8, i / 64 % 8, i / 512)) {
        let b = exact::basis(u, v, x, y);
        assert!(b.iter().all(|n| n.abs() <= 8));
        let sum = b[0] as f64 + (1..8).map(|j| b[j] as f64 * c(j)).sum::<f64>();
        assert!(
            (sum / 32.0 - k(u, x) * k(v, y)).abs() < 1e-12,
            "{u} {v} {x} {y}"
        );
    }
}
