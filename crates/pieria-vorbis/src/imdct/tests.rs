use super::*;

/// The transform straight from its definition, in f64.
fn direct(input: &[f32]) -> Vec<f64> {
    let m = input.len();
    let n = 2 * m;
    (0..n)
        .map(|i| {
            input
                .iter()
                .enumerate()
                .map(|(k, &x)| {
                    let a = PI / m as f64 * (i as f64 + 0.5 + n as f64 / 4.0) * (k as f64 + 0.5);
                    f64::from(x) * a.cos()
                })
                .sum()
        })
        .collect()
}

#[test]
fn matches_the_definition_at_every_block_size() {
    for bits in 6..=13 {
        let n = 1usize << bits;
        let input: Vec<f32> = (0..n / 2)
            .map(|k| ((k * 7919 % 1009) as f32 / 1009.0 - 0.5) * if k % 3 == 0 { 2.0 } else { 0.3 })
            .collect();
        let mut output = vec![0.0; n];
        Imdct::new(n).inverse(&input, &mut output, &mut Work::default());
        let expect = direct(&input);
        let scale = expect.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let worst = output
            .iter()
            .zip(&expect)
            .fold(0.0f64, |m, (&a, &b)| m.max((f64::from(a) - b).abs()));
        assert!(worst < scale * 2e-6, "n = {n}: off by {worst} of {scale}");
    }
}

#[test]
fn the_fft_matches_a_dft() {
    // One size with a radix-2 pass before the radix-4 ones, and two without.
    for (n, l) in [(64, 16), (128, 32), (2048, 512)] {
        check_fft(&Imdct::new(n), l);
    }
}

fn check_fft(imdct: &Imdct, l: usize) {
    let x: Vec<(f64, f64)> = (0..l)
        .map(|i| ((i as f64 * 0.37).sin(), (i as f64 * 0.11).cos()))
        .collect();
    let mut re = vec![0.0f32; l];
    let mut im = vec![0.0f32; l];
    for (i, &(a, b)) in x.iter().enumerate() {
        re[imdct.order[i] as usize] = a as f32;
        im[imdct.order[i] as usize] = b as f32;
    }
    imdct.fft.run(&mut re, &mut im);
    for k in 0..l {
        let (mut sr, mut si) = (0.0, 0.0);
        for (j, &(a, b)) in x.iter().enumerate() {
            let w = 2.0 * PI * (j * k) as f64 / l as f64;
            sr += a * w.cos() - b * w.sin();
            si += a * w.sin() + b * w.cos();
        }
        let tolerance = 1e-5 * l as f64;
        assert!(
            (f64::from(re[k]) - sr).abs() < tolerance && (f64::from(im[k]) - si).abs() < tolerance,
            "{l}, {k}: {} {} vs {sr} {si}",
            re[k],
            im[k]
        );
    }
}
