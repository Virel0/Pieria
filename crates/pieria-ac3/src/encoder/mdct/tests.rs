use super::*;
use crate::imdct::Imdct;

/// A deterministic signal in −0.5 to 0.5.
fn signal(n: usize, seed: u32) -> Vec<f32> {
    let mut s = seed | 1;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s as f32 / u32::MAX as f32) - 0.5
        })
        .collect()
}

/// 7.2.3.2's formula, summed directly in `f64`.
fn direct(x: &[f64], alpha: f64) -> Vec<f64> {
    let n = x.len() as f64;
    (0..x.len() / 2)
        .map(|k| {
            let k = k as f64;
            let sum: f64 = x
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let i = i as f64;
                    let phase =
                        std::f64::consts::TAU / (4.0 * n) * (2.0 * i + 1.0) * (2.0 * k + 1.0)
                            + std::f64::consts::FRAC_PI_4 * (2.0 * k + 1.0) * (1.0 + alpha);
                    v * phase.cos()
                })
                .sum();
            -2.0 / n * sum
        })
        .collect()
}

#[test]
fn matches_the_formula() {
    let mut mdct = Mdct::new();
    let x: [f32; WINDOW] = signal(WINDOW, 7).try_into().unwrap();
    let windowed: Vec<f64> = x
        .iter()
        .zip(&mdct.window)
        .map(|(&s, &w)| f64::from(s) * f64::from(w))
        .collect();
    let mut out = [0f32; BLOCK];
    mdct.run(&x, false, &mut out);
    for (a, b) in out.iter().zip(direct(&windowed, 0.0)) {
        assert!((f64::from(*a) - b).abs() < 1e-5, "{a} {b}");
    }
    mdct.run(&x, true, &mut out);
    let first = direct(&windowed[..BLOCK], -1.0);
    let second = direct(&windowed[BLOCK..], 1.0);
    for (k, (a, b)) in first.iter().zip(&second).enumerate() {
        assert!((f64::from(out[2 * k]) - a).abs() < 1e-5);
        assert!((f64::from(out[2 * k + 1]) - b).abs() < 1e-5);
    }
}

/// The decoder's inverse transform gives the samples back, 256 late, whatever mix of long and
/// short blocks they were cut into.
#[test]
fn the_inverse_gives_the_signal_back() {
    let blocks = 40;
    let x = signal(BLOCK * (blocks + 1), 3);
    let mut mdct = Mdct::new();
    let mut imdct = Imdct::new();
    let mut delay = [0f32; BLOCK];
    let mut worst = 0f32;
    for g in 0..blocks {
        let short = g % 3 == 1 || g % 7 == 0;
        let input: [f32; WINDOW] = x[BLOCK * g..BLOCK * g + WINDOW].try_into().unwrap();
        let mut coefficients = [0f32; BLOCK];
        mdct.run(&input, short, &mut coefficients);
        let mut out = [0f32; BLOCK];
        imdct.run(&coefficients, short, &mut delay, &mut out);
        if g > 0 {
            for (a, b) in out.iter().zip(&x[BLOCK * g..]) {
                worst = worst.max((a - b).abs());
            }
        }
    }
    assert!(worst < 1e-5, "{worst}");
}
