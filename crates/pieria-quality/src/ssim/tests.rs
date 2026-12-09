use super::*;
use crate::tests::noise;

#[test]
fn taps_are_the_gaussian() {
    let g: Vec<f64> = (-5i32..=5)
        .map(|i| (-f64::from(i * i) / 4.5).exp())
        .collect();
    let sum: f64 = g.iter().sum();
    for (tap, g) in TAPS.iter().zip(&g) {
        assert!((tap - g / sum).abs() < 1e-17, "{tap} against {}", g / sum);
    }
    assert!((TAPS.iter().sum::<f64>() - 1.0).abs() < 1e-15);
}

/// The paper's equations 14 to 16 place by place, with the 121 weights `TAPS[i]·TAPS[j]`.
fn by_definition(a: &[u16], b: &[u16], w: usize, h: usize, bits: u32) -> f64 {
    let (c1, c2) = crate::constants(bits);
    let (mut total, mut places) = (0.0, 0);
    for top in 0..=h - SIDE {
        for left in 0..=w - SIDE {
            let at = |p: &[u16], i: usize, j: usize| f64::from(p[(top + i) * w + left + j]);
            let sum = |f: &dyn Fn(usize, usize) -> f64| {
                let mut s = 0.0;
                for (i, ti) in TAPS.iter().enumerate() {
                    for (j, tj) in TAPS.iter().enumerate() {
                        s += ti * tj * f(i, j);
                    }
                }
                s
            };
            let mx = sum(&|i, j| at(a, i, j));
            let my = sum(&|i, j| at(b, i, j));
            let vx = sum(&|i, j| (at(a, i, j) - mx).powi(2));
            let vy = sum(&|i, j| (at(b, i, j) - my).powi(2));
            let cxy = sum(&|i, j| (at(a, i, j) - mx) * (at(b, i, j) - my));
            total += crate::index(mx, my, vx, vy, cxy, c1, c2);
            places += 1;
        }
    }
    total / f64::from(places)
}

#[test]
fn the_two_passes_give_the_definition() {
    for (w, h, bits) in [(11, 11, 8), (23, 17, 8), (40, 13, 10), (12, 30, 10)] {
        let a = noise(w * h, bits, 3);
        let b: Vec<u16> = noise(w * h, bits, 4)
            .iter()
            .zip(&a)
            .map(|(&n, &x)| x / 4 * 3 + n / 4)
            .collect();
        let want = by_definition(&a, &b, w, h, bits);
        let got = Gaussian::default().plane(&a, &b, w, h, bits).unwrap();
        assert!((got - want).abs() < 1e-12, "{w}×{h}: {got} against {want}");
    }
}

#[test]
fn a_sample_off_in_one_window_scores_as_worked_by_hand() {
    // One 11×11 window: x all 100, y 100 but for the middle sample at 110. With c, the
    // middle weight TAPS[5]², μy = 100 + 10c, σy² = 100·c·(1 − c), and σx = σxy = 0.
    let a = vec![100; 121];
    let mut b = a.clone();
    b[60] = 110;
    let c = TAPS[5] * TAPS[5];
    let my = 100.0 + 10.0 * c;
    let (c1, c2) = ((0.01f64 * 255.0).powi(2), (0.03f64 * 255.0).powi(2));
    let want = (200.0 * my + c1) * c2 / ((1e4 + my * my + c1) * (100.0 * c * (1.0 - c) + c2));
    let got = Gaussian::default().plane(&a, &b, 11, 11, 8).unwrap();
    assert!((got - want).abs() < 1e-13, "{got} against {want}");
}

#[test]
fn planes_of_the_wrong_size_give_none() {
    let a = vec![0; 121];
    assert_eq!(Gaussian::default().plane(&a, &a, 10, 12, 8), None);
    assert_eq!(Gaussian::default().plane(&a, &a[..120], 11, 11, 8), None);
}
