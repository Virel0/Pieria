use super::*;

/// The inverse DFT, term by term, in f64.
fn naive(re: &[f64], im: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let n = re.len();
    let mut out = (vec![0.0; n], vec![0.0; n]);
    for j in 0..n {
        for k in 0..n {
            let a = std::f64::consts::TAU * (j * k % n) as f64 / n as f64;
            out.0[j] += re[k] * a.cos() - im[k] * a.sin();
            out.1[j] += re[k] * a.sin() + im[k] * a.cos();
        }
    }
    out
}

#[test]
fn matches_the_dft_at_every_size() {
    for n in [4, 8, 16, 32, 64, 128, 256, 512] {
        let fft = Fft::new(n);
        let re: Vec<f64> = (0..n)
            .map(|k| ((k * 37 + 11) % 23) as f64 / 23.0 - 0.5)
            .collect();
        let im: Vec<f64> = (0..n)
            .map(|k| ((k * 53 + 7) % 29) as f64 / 29.0 - 0.5)
            .collect();
        let (mut r, mut i) = (vec![0f32; n], vec![0f32; n]);
        for k in 0..n {
            r[fft.place(k)] = re[k] as f32;
            i[fft.place(k)] = im[k] as f32;
        }
        fft.run(&mut r, &mut i);
        let (er, ei) = naive(&re, &im);
        for j in 0..n {
            assert!((f64::from(r[j]) - er[j]).abs() < 1e-5 * n as f64, "{n} {j}");
            assert!((f64::from(i[j]) - ei[j]).abs() < 1e-5 * n as f64, "{n} {j}");
        }
    }
}
