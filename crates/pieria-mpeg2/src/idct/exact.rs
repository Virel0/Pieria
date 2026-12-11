//! One sample of the inverse DCT computed exactly, for the samples single precision can't
//! settle. Every basis product `K[u][x] K[v][y]` is a rational combination of the cosines
//! `c_j = cos(jπ/16)`, and `1, c_1, …, c_7` are linearly independent over the rationals (they
//! are `1` and the first seven Chebyshev polynomials of `c_1`, whose field has degree 8), so a
//! sample is `S = (n_0 + Σ n_j c_j) / 32` for integers `n_j` worked out from the coefficients:
//! it is rational, and decided by integers, exactly when `n_1` to `n_7` are 0.
//!
//! Otherwise `S` is irrational, and which side of a half `h + 1/2` it lies on is the sign of
//! `γ = 64S − 64(h + 1/2) = 2n_0 − 64h − 32 + Σ n_j (2c_j)`, a nonzero algebraic integer (the
//! `2c_j` are). Its norm, the product of its 8 conjugates, is a nonzero integer, and each
//! conjugate is a sample of the same transform with the cosines permuted and signs changed, so
//! under `2^22` in magnitude for coefficients in [-2048, 2047]: `|γ| ≥ 2^-154`. The `2c_j` are
//! held to 192 bits, and `|n_j| < 2^20`, so the sum's error is under `2^-169`, and its sign is
//! `γ`'s.

use std::sync::LazyLock;

/// `2cos(jπ/16)` for j = 1 to 7, times 2^192 and cut to an integer, as its top bits and its
/// low 96.
const TWICE_COS: [(i128, i128); 7] = [
    (0x1f6297cff75cb02ac42e546c3, 0xfa54e45d8be81c7fb1e315c3),
    (0x1d906bcf328d4628afcc20463, 0x583ac301e1507a79a1b5d36b),
    (0x1a9b66290ea1a3033ec61d16d, 0xb5907cd168d23a5f33d93d55),
    (0x16a09e667f3bcc908b2fb1366, 0xea957d3e3adec17512775099),
    (0x11c73b39ae68c86c977499fd9, 0x7fea90cef94fae935bf7467d),
    (0xc3ef1535754b168d3122c2a5, 0x9efddc377be3eb69567bc498),
    (0x63e2e0f1a6982ad92e646007, 0x27e66c27e729cb1a252e5e3a),
];

/// 2^96.
const LOW: i128 = 1 << 96;

/// [`basis`] for every (u, v, x, y), at `((y * 8 + x) * 8 + v) * 8 + u`, built on first use.
static BASIS: LazyLock<Vec<[i8; 8]>> = LazyLock::new(|| {
    (0..4096)
        .map(|i| basis(i % 8, i / 8 % 8, i / 64 % 8, i / 512).map(|n| n as i8))
        .collect()
});

/// `32 K[u][x] K[v][y]` as integers over `1, c_1, …, c_7`, each from -8 to 8.
pub(crate) fn basis(u: usize, v: usize, x: usize, y: usize) -> [i64; 8] {
    // K[u][x] = C(u)/2 · cos((2x + 1)uπ/16), and C(0) = 1/√2 = c_4, so the product is
    // 32/4 = 8 times a product of two to four cosines.
    let mut factors = vec![(2 * x + 1) * u, (2 * y + 1) * v];
    factors.extend([u, v].iter().filter(|&&w| w == 0).map(|_| 4));
    // c_a c_b = (c_{a+b} + c_{a−b}) / 2: expand, counting halves.
    let mut terms: Vec<(usize, i64)> = vec![(factors.first().copied().unwrap_or(0), 1)];
    for &b in factors.iter().skip(1) {
        terms = terms
            .iter()
            .flat_map(|&(a, c)| [(a + b, c), (a.abs_diff(b), c)])
            .collect();
    }
    let halves = factors.len() - 1;
    let mut out = [0i64; 8];
    for (j, c) in terms {
        // cos(jπ/16) has period 32 and is even; cos(π) = -1, cos(π/2) = 0, and
        // cos((16 − j)π/16) = −cos(jπ/16).
        let j = j % 32;
        let j = if j > 16 { 32 - j } else { j };
        let (at, sign) = match j {
            0 => (0, 1),
            16 => (0, -1),
            8 => continue,
            j if j < 8 => (j, 1),
            j => (16 - j, -1),
        };
        if let Some(o) = out.get_mut(at) {
            *o += sign * c * (8 >> halves);
        }
    }
    out
}

/// Sample (x, y) of the transform of `block`, exactly rounded (halves away from zero) and
/// saturated to [-256, 255].
pub(crate) fn sample(block: &[i32; 64], x: usize, y: usize) -> i32 {
    let mut n = [0i64; 8];
    let table = BASIS
        .get((y * 8 + x) * 64..(y * 8 + x + 1) * 64)
        .unwrap_or_default();
    for (&f, b) in block.iter().zip(table).filter(|(f, _)| **f != 0) {
        for (n, &b) in n.iter_mut().zip(b) {
            *n += i64::from(f) * i64::from(b);
        }
    }
    let [n0, rest @ ..] = n;
    let value = if rest.iter().all(|&n| n == 0) {
        // Rational: n_0 / 32, rounded on its magnitude.
        let r = (n0.abs() + 16) / 32;
        if n0 < 0 { -r } else { r }
    } else {
        irrational(n0, &rest)
    };
    value.clamp(-256, 255) as i32
}

/// The rounding of an irrational sample `(n0 + Σ rest[j−1] c_j) / 32`.
fn irrational(n0: i64, rest: &[i64; 7]) -> i64 {
    let (mut high, mut low, mut estimate) = (0i128, 0i128, n0 as f64);
    for (&n, &(h, l)) in rest.iter().zip(&TWICE_COS) {
        high += i128::from(n) * h;
        low += i128::from(n) * l;
        estimate += n as f64 * (h as f64 / LOW as f64) / 2.0;
    }
    // The half to compare with: below the nearest whole number at or under the estimate.
    let floor = (estimate / 32.0).floor() as i64;
    // γ · 2^192 = (high − T · 2^96) · 2^96 + low, with T = 64 floor + 32 − 2 n0.
    let target = i128::from(64 * floor + 32 - 2 * n0);
    let above = high + low.div_euclid(LOW) - target * LOW;
    let positive = above > 0 || (above == 0 && low.rem_euclid(LOW) > 0);
    if positive { floor + 1 } else { floor }
}
