//! The interpolating filters' taps: Kaiser-windowed sincs.

/// The `count` taps of a Kaiser-windowed sinc that puts a value `fraction` of the way from a
/// sample to the next, from the `count / 2` samples before it and `count / 2` after, scaled to
/// pass a constant unchanged.
pub(super) fn taps(count: usize, fraction: f64, beta: f64) -> Vec<f32> {
    let reach = count as f64 / 2.0;
    let raw: Vec<f64> = (0..count)
        .map(|m| {
            let distance = m as f64 + 1.0 - reach - fraction;
            sinc(distance) * kaiser(distance / reach, beta)
        })
        .collect();
    let sum: f64 = raw.iter().sum();
    raw.iter().map(|&t| (t / sum) as f32).collect()
}

fn sinc(x: f64) -> f64 {
    let x = std::f64::consts::PI * x;
    if x == 0.0 { 1.0 } else { x.sin() / x }
}

/// The Kaiser window at `r` (-1 to 1 across it).
fn kaiser(r: f64, beta: f64) -> f64 {
    bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(beta)
}

/// The modified Bessel function of the first kind, order 0, by its power series, which
/// converges fast for the arguments a window needs.
fn bessel_i0(x: f64) -> f64 {
    let quarter = x * x / 4.0;
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..60 {
        term *= quarter / (k * k) as f64;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}
