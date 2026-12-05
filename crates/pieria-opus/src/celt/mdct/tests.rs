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
fn the_fft_is_the_inverse_dft() {
    let mut m = Mdct::new();
    for shift in 0..4 {
        let n = 480 >> shift;
        let input: Vec<Complex> = (0..n)
            .map(|i| Complex {
                re: ((i * 7) % 13) as f32 - 6.0,
                im: ((i * 5) % 11) as f32 - 5.0,
            })
            .collect();
        m.f2[..n].copy_from_slice(&input);
        ifft(&m.plans, &mut m.f, &m.f2, n, shift);
        for k in 0..n {
            let (mut re, mut im) = (0f64, 0f64);
            for (j, x) in input.iter().enumerate() {
                let phase = 2.0 * std::f64::consts::PI * (j * k) as f64 / n as f64;
                re += f64::from(x.re) * phase.cos() - f64::from(x.im) * phase.sin();
                im += f64::from(x.re) * phase.sin() + f64::from(x.im) * phase.cos();
            }
            assert!((f64::from(m.f[k].re) - re).abs() < 1e-2, "n {n} bin {k}");
            assert!((f64::from(m.f[k].im) - im).abs() < 1e-2, "n {n} bin {k}");
        }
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
    m.backward(&input, &mut out, 1, 1);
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
