use super::*;

#[test]
fn the_fft_is_the_inverse_dft() {
    for shift in 0..4 {
        let n = 480 >> shift;
        let plan = plan(n);
        let in_re: Vec<f32> = (0..n).map(|i| ((i * 7) % 13) as f32 - 6.0).collect();
        let in_im: Vec<f32> = (0..n).map(|i| ((i * 5) % 11) as f32 - 5.0).collect();
        let (mut re, mut im) = (vec![0f32; n], vec![0f32; n]);
        let (mut w_re, mut w_im) = (
            vec![f32::NAN; scratch_len(n)],
            vec![f32::NAN; scratch_len(n)],
        );
        // Places no input fills stay NaN: they must never reach an output.
        for (at, &i) in plan.inputs().iter().enumerate() {
            if i < n {
                (w_re[at], w_im[at]) = (in_re[i], in_im[i]);
            }
        }
        inverse(&plan, (&w_re, &w_im), (&mut re, &mut im));
        for k in 0..n {
            let (mut want_re, mut want_im) = (0f64, 0f64);
            for (j, (&x_re, &x_im)) in in_re.iter().zip(&in_im).enumerate() {
                let phase = 2.0 * std::f64::consts::PI * (j * k) as f64 / n as f64;
                want_re += f64::from(x_re) * phase.cos() - f64::from(x_im) * phase.sin();
                want_im += f64::from(x_re) * phase.sin() + f64::from(x_im) * phase.cos();
            }
            assert!((f64::from(re[k]) - want_re).abs() < 1e-2, "n {n} bin {k}");
            assert!((f64::from(im[k]) - want_im).abs() < 1e-2, "n {n} bin {k}");
        }
    }
}
