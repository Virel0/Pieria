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

/// The transform one value at a time, in the order of operations the specification's steps
/// give: the first rotation scattered into bit-reversed places, the FFT's stages (two without
/// multiplying, a radix-2 one where the size asks, then radix-4 ones), the second rotation
/// and the unfolding. The four-lane code must give the same bits.
fn one_at_a_time(n: usize, input: &[f32]) -> Vec<f32> {
    let (m, l) = (n / 2, n / 4);
    let tw = |s: usize, j: usize| {
        let a = 2.0 * PI * j as f64 / s as f64;
        (a.cos() as f32, a.sin() as f32)
    };
    let bits = l.trailing_zeros();
    let (mut re, mut im) = (vec![0f32; l], vec![0f32; l]);
    for j in 0..l {
        let a0 = PI * j as f64 / m as f64;
        let (c, s) = (a0.cos() as f32, a0.sin() as f32);
        let (a, b) = (input[2 * j], -input[m - 1 - 2 * j]);
        let to = ((j as u32).reverse_bits() >> (32 - bits)) as usize;
        re[to] = a * c - b * s;
        im[to] = a * s + b * c;
    }
    for g in (0..l).step_by(4) {
        let (r, i) = (&mut re[g..g + 4], &mut im[g..g + 4]);
        let (a0r, a0i, a1r, a1i) = (r[0] + r[1], i[0] + i[1], r[0] - r[1], i[0] - i[1]);
        let (a2r, a2i, a3r, a3i) = (r[2] + r[3], i[2] + i[3], r[2] - r[3], i[2] - i[3]);
        (r[0], i[0], r[2], i[2]) = (a0r + a2r, a0i + a2i, a0r - a2r, a0i - a2i);
        (r[1], i[1], r[3], i[3]) = (a1r - a3i, a1i + a3r, a1r + a3i, a1i - a3r);
    }
    let mut done = 4;
    if (bits - 2) % 2 == 1 {
        for g in (0..l).step_by(8) {
            for j in 0..4 {
                let (c, s) = tw(8, j);
                let (a, b) = (g + j, g + j + 4);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - tr, im[a] - ti);
                (re[a], im[a]) = (re[a] + tr, im[a] + ti);
            }
        }
        done = 8;
    }
    while done < l {
        let s = done * 4;
        let q = s / 4;
        for g in (0..l).step_by(s) {
            for j in 0..q {
                let ((c1, s1), (c2, s2)) = (tw(s, j), tw(s, 2 * j));
                let x = [g + j, g + j + q, g + j + 2 * q, g + j + 3 * q];
                let rot = |r: f32, i: f32, c: f32, s: f32| (r * c - i * s, r * s + i * c);
                let (t1r, t1i) = rot(re[x[1]], im[x[1]], c2, s2);
                let (t3r, t3i) = rot(re[x[3]], im[x[3]], c2, s2);
                let (a0r, a0i, a1r, a1i) = (
                    re[x[0]] + t1r,
                    im[x[0]] + t1i,
                    re[x[0]] - t1r,
                    im[x[0]] - t1i,
                );
                let (a2r, a2i, a3r, a3i) = (
                    re[x[2]] + t3r,
                    im[x[2]] + t3i,
                    re[x[2]] - t3r,
                    im[x[2]] - t3i,
                );
                let (u2r, u2i) = rot(a2r, a2i, c1, s1);
                let (u3r, u3i) = rot(a3r, a3i, c1, s1);
                (re[x[0]], im[x[0]], re[x[2]], im[x[2]]) =
                    (a0r + u2r, a0i + u2i, a0r - u2r, a0i - u2i);
                (re[x[1]], im[x[1]], re[x[3]], im[x[3]]) =
                    (a1r - u3i, a1i + u3r, a1r + u3i, a1i - u3r);
            }
        }
        done = s;
    }
    let mut y = vec![0f32; n];
    let q = m / 2;
    for k in 0..l {
        let a = PI * (k as f64 + 0.25) / m as f64;
        let (c, s) = (a.cos() as f32, a.sin() as f32);
        let even = re[k] * c - im[k] * s;
        let odd = re[k] * s + im[k] * c;
        // v(i) lands at y(i - q) for i >= q... by y(n) = v(n + q), -v(3q - 1 - n), -v(n - 3q).
        for (v, i) in [(even, 2 * k), (odd, m - 1 - 2 * k)] {
            if i >= q {
                y[i - q] = v;
            }
            y[3 * q - 1 - i] = -v;
            if i < q {
                y[i + 3 * q] = -v;
            }
        }
    }
    y
}

#[test]
fn gives_the_same_bits_as_one_value_at_a_time() {
    for bits in 6..=13 {
        let n = 1usize << bits;
        for seed in 0..3u32 {
            let input: Vec<f32> = (0..n / 2)
                .map(|k| {
                    let x = (k as u32)
                        .wrapping_mul(2_654_435_761)
                        .wrapping_add(seed * 97);
                    (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5
                })
                .collect();
            let mut output = vec![0.0; n];
            Imdct::new(n).inverse(&input, &mut output, &mut Work::default());
            let want = one_at_a_time(n, &input);
            let same = output
                .iter()
                .zip(&want)
                .all(|(a, b)| a.to_bits() == b.to_bits());
            assert!(same, "n = {n}, seed {seed}");
        }
    }
}
