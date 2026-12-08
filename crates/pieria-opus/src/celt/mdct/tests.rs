use super::*;

#[test]
fn the_window_is_power_complementary() {
    let m = Mdct::new();
    for i in 0..OVERLAP {
        let sum = m.window[i] * m.window[i] + m.window[OVERLAP - 1 - i] * m.window[OVERLAP - 1 - i];
        assert!((sum - 1.0).abs() < 1e-6, "{i}: {sum}");
    }
}

#[test]
fn the_inverse_mdct_is_a_scaled_cosine_sum() {
    // Away from the window, out[i] is the sum of X[k] cos(2 pi / N (n + 1/2 + N / 4)(k + 1/2))
    // for the transform's sample n = i + N / 4 - OVERLAP / 2, up to one scale for all of them.
    let mut m = Mdct::new();
    let n = 960;
    let input: Vec<f32> = (0..n / 2).map(|k| ((k * 3) % 7) as f32 - 3.0).collect();
    let mut out = vec![0f32; n / 2 + OVERLAP];
    m.backward_with::<false>(&input, &mut out, 1, 1);
    let mut scale = None;
    for (i, &got) in out.iter().enumerate().take(n / 2).skip(OVERLAP) {
        let t = (i + n / 4 - OVERLAP / 2) as f64;
        let naive: f64 = input
            .iter()
            .enumerate()
            .map(|(k, &x)| {
                let arg = 2.0 * std::f64::consts::PI / n as f64
                    * (t + 0.5 + n as f64 / 4.0)
                    * (k as f64 + 0.5);
                f64::from(x) * arg.cos()
            })
            .sum();
        if naive.abs() < 1.0 {
            continue;
        }
        let s = f64::from(got) / naive;
        let s0 = *scale.get_or_insert(s);
        assert!(
            (s - s0).abs() < 1e-3 * s0.abs(),
            "sample {i}: scale {s} for {s0}"
        );
    }
    assert!(scale.is_some());
}
