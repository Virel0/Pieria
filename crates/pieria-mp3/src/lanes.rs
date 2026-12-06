//! Four lanes of `f32` worked on together: plain arrays whose operations the compiler turns
//! into one vector instruction each, so a transform written once for a lane runs on four
//! subbands or slots at a time, in safe Rust and with each lane's arithmetic exactly what it
//! would be alone.

/// Four lanes.
pub(crate) type V = [f32; 4];

/// A complex number in each of four lanes: real parts, imaginary parts.
pub(crate) type C = (V, V);

/// Every lane `v`.
#[inline(always)]
pub(crate) fn splat(v: f32) -> V {
    [v; 4]
}

/// a + b.
#[inline(always)]
pub(crate) fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// a - b.
#[inline(always)]
pub(crate) fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// a b.
#[inline(always)]
pub(crate) fn mul(a: V, b: V) -> V {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]]
}

/// -a.
#[inline(always)]
pub(crate) fn neg(a: V) -> V {
    [-a[0], -a[1], -a[2], -a[3]]
}

/// z w, for a constant w = (re, im).
#[inline(always)]
pub(crate) fn cmul(z: C, (re, im): (f32, f32)) -> C {
    let (a, b) = z;
    let (re, im) = (splat(re), splat(im));
    (sub(mul(a, re), mul(b, im)), add(mul(a, im), mul(b, re)))
}

/// sqrt(3) / 2, the sine of the three-point DFT's angle.
const SIN_THIRD: f32 = 0.866_025_4;

/// The three-point DFT X(k) = sum over n of x(n) e^(-2 pi i n k / 3).
#[inline(always)]
pub(crate) fn dft3(a: C, b: C, c: C) -> [C; 3] {
    let s = (add(b.0, c.0), add(b.1, c.1));
    let d = (sub(b.0, c.0), sub(b.1, c.1));
    let half = splat(0.5);
    let t = (sub(a.0, mul(s.0, half)), sub(a.1, mul(s.1, half)));
    let h = splat(SIN_THIRD);
    // e^(-2 pi i / 3) = -1/2 - i sqrt(3)/2: X(1) = t - i h d, X(2) = t + i h d.
    let (hr, hi) = (mul(d.0, h), mul(d.1, h));
    [
        (add(a.0, s.0), add(a.1, s.1)),
        (add(t.0, hi), sub(t.1, hr)),
        (sub(t.0, hi), add(t.1, hr)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sin_third_is_sqrt_3_over_2() {
        assert_eq!(SIN_THIRD, (3.0f64.sqrt() / 2.0) as f32);
    }

    #[test]
    fn dft3_matches_its_definition() {
        let x: [C; 3] = [
            ([1.0, 0.5, -2.0, 0.0], [0.0, 1.0, 0.25, 3.0]),
            ([-1.5, 2.0, 0.75, 1.0], [2.0, -0.5, 1.0, 0.0]),
            ([0.5, 0.0, 1.0, -1.0], [-1.0, 0.25, 0.0, 2.0]),
        ];
        let got = dft3(x[0], x[1], x[2]);
        for (k, out) in got.iter().enumerate() {
            for lane in 0..4 {
                let (mut re, mut im) = (0.0f64, 0.0f64);
                for (n, (r, i)) in x.iter().enumerate() {
                    let angle = -2.0 * std::f64::consts::PI * (n * k) as f64 / 3.0;
                    let (r, i) = (f64::from(r[lane]), f64::from(i[lane]));
                    re += r * angle.cos() - i * angle.sin();
                    im += r * angle.sin() + i * angle.cos();
                }
                assert!((f64::from(out.0[lane]) - re).abs() < 1e-5);
                assert!((f64::from(out.1[lane]) - im).abs() < 1e-5);
            }
        }
    }
}
