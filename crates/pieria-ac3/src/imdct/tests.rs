use super::*;

/// The encoder's forward transform (7.2.3.2) of a windowed block, long or as two short ones
/// interleaved, in f64.
fn forward(block: &[f64; 512], short: bool) -> [f32; BLOCK] {
    let transform = |x: &[f64], k: usize, alpha: f64| {
        let n = x.len() as f64;
        let k2 = (2 * k + 1) as f64;
        let sum: f64 = x
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let a = std::f64::consts::TAU / (4.0 * n) * (2 * i + 1) as f64 * k2
                    + std::f64::consts::FRAC_PI_4 * k2 * (1.0 + alpha);
                v * a.cos()
            })
            .sum();
        -2.0 / n * sum
    };
    let mut out = [0f32; BLOCK];
    for (k, slot) in out.iter_mut().enumerate() {
        *slot = if short {
            let (half, alpha) = if k % 2 == 0 {
                (&block[..256], -1.0)
            } else {
                (&block[256..], 1.0)
            };
            transform(half, k / 2, alpha) as f32
        } else {
            transform(block, k, 0.0) as f32
        };
    }
    out
}

#[test]
fn the_window_is_table_6_33() {
    let w = kbd_window();
    // A few of its entries, to the table's five decimals.
    let table = [
        (0, 0.00014),
        (9, 0.00187),
        (100, 0.44030),
        (128, 0.71150),
        (130, 0.72877),
        (255, 1.0),
    ];
    for (i, v) in table {
        assert!((w[i] - v).abs() < 5e-6, "{i}");
    }
    // Princen-Bradley: w[n]² + w[N/2 − n − 1]² = 1, which the overlap-add relies on.
    for n in 0..BLOCK {
        assert!((w[n] * w[n] + w[BLOCK - 1 - n] * w[BLOCK - 1 - n] - 1.0).abs() < 1e-12);
    }
}

#[test]
fn reconstructs_what_the_forward_transform_took() {
    // A signal of 9 blocks, transformed as an encoder would with blocks of either length (long,
    // short, two short in a row, long after short), then decoded: from the second block on the
    // overlap-add gives the signal back.
    let blocks = 9;
    let signal: Vec<f64> = (0..256 * (blocks + 1))
        .map(|i| {
            let t = i as f64;
            0.3 * (t * 0.05).sin() + 0.2 * (t * 0.73).cos() + if i == 900 { 0.4 } else { 0.0 }
        })
        .collect();
    let w = kbd_window();
    let window = |i: usize| if i < 256 { w[i] } else { w[511 - i] };
    let lengths = [false, true, true, false, true, false, false, true, false];
    let mut imdct = Imdct::new();
    let mut delay = [0f32; BLOCK];
    let mut out = [0f32; BLOCK];
    for (b, &short) in lengths.iter().enumerate() {
        let mut block = [0f64; 512];
        for i in 0..512 {
            block[i] = signal[256 * b + i] * window(i);
        }
        let coefficients = forward(&block, short);
        imdct.run(&coefficients, short, &mut delay, &mut out);
        if b > 0 {
            for i in 0..BLOCK {
                let want = signal[256 * b + i];
                assert!(
                    (f64::from(out[i]) - want).abs() < 2e-5,
                    "block {b} sample {i}"
                );
            }
        }
    }
}
