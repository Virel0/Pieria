//! Tests for the DCT-IV through the FFT.

use super::*;

/// Spectra to transform: random lines at sizes from 1e-9 to 1e3, a single line, and zeros.
fn spectra() -> Vec<[f32; LINES]> {
    let mut state = 11u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state
    };
    let mut out = vec![[0.0; LINES]];
    for k in [0, 1, 63, 64, 127] {
        let mut x = [0.0; LINES];
        x[k] = 1.0;
        out.push(x);
    }
    for i in 0..200 {
        let scale = f32::powi(10.0, i % 13 - 9);
        out.push(std::array::from_fn(|_| {
            ((next() >> 8) as f32 / 16_777_216.0 - 0.5) * scale
        }));
    }
    out
}

/// The DCT-IV in double precision.
fn exact(x: &[f32; LINES]) -> [f64; LINES] {
    std::array::from_fn(|m| {
        let terms = x.iter().enumerate().map(|(k, &v)| {
            let a = std::f64::consts::PI / LINES as f64 * (m as f64 + 0.5) * (k as f64 + 0.5);
            a.cos() * f64::from(v)
        });
        terms.sum()
    })
}

/// The lines of one spectrum.
fn alone(dct: &mut Dct4, x: &[f32; LINES]) -> [f32; LINES] {
    let mut z = [[0.0; LINES]; LANES];
    dct.run(&[*x, [0.0; LINES], [0.0; LINES], [0.0; LINES]], &mut z);
    z[0]
}

/// A spectrum's lines are the same, bit for bit, in every lane and whatever runs beside it.
#[test]
fn lanes_run_alone_bit_for_bit() {
    let mut dct = Dct4::new();
    let all = spectra();
    for group in all.as_chunks::<LANES>().0 {
        for turn in 0..LANES {
            let x: [[f32; LINES]; LANES] = std::array::from_fn(|l| group[(l + turn) % LANES]);
            let mut z = [[1.0; LINES]; LANES];
            dct.run(&x, &mut z);
            for (x, z) in x.iter().zip(&z) {
                assert_eq!(z.map(f32::to_bits), alone(&mut dct, x).map(f32::to_bits));
            }
        }
    }
}

/// The largest difference of a line from the exact transform over the spectra, as a share of
/// the spectrum's root sum of squares, of `transform`.
fn worst(mut transform: impl FnMut(&[f32; LINES]) -> [f32; LINES]) -> f64 {
    let mut worst = 0.0f64;
    for x in spectra() {
        let size = x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>().sqrt();
        for (z, e) in transform(&x).iter().zip(exact(&x)) {
            let apart = (f64::from(*z) - e).abs();
            assert!(size > 0.0 || apart == 0.0);
            if size > 0.0 {
                worst = worst.max(apart / size);
            }
        }
    }
    worst
}

/// Every line is within 6e-7 of the spectrum's root sum of squares from the exact transform
/// (4.8e-7 measured), nearer than the sums straight from the definition the decoder ran before
/// (1.05e-6).
#[test]
fn lines_are_near_the_exact_transform() {
    let mut dct = Dct4::new();
    let fast = worst(|x| alone(&mut dct, x));
    let synthesis = super::super::Synthesis::new(1);
    let direct = worst(|x| {
        let mut z = [0.0; LINES];
        super::super::dct4(&synthesis.cosines, x, &mut z);
        z
    });
    assert!(fast < 6e-7, "{fast}");
    assert!(fast < direct, "{fast} against {direct}");
}
