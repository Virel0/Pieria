//! Tests for the tonal part's transform.

use super::*;

/// The DCT-IV as first written, the twin [`dct4`] is held to: each output line's products summed
/// with `Iterator::sum`, the cosines by row.
fn dct4_by_rows(x: &[f32; LINES]) -> [f32; LINES] {
    std::array::from_fn(|m| {
        let row = (0..LINES).map(|k| {
            let a = std::f64::consts::PI / LINES as f64 * (m as f64 + 0.5) * (k as f64 + 0.5);
            a.cos() as f32
        });
        row.zip(x).map(|(c, v)| c * v).sum()
    })
}

/// The inverse MDCT's windowing and overlap as first written, sample by sample, the twin of
/// [`overlap_add`].
fn overlap_add_by_samples(z: &[f32; LINES], out: &mut [f32; LINES], overlap: &mut [f32; LINES]) {
    let window = |n: usize| WINDOW[if n < LINES { n } else { 2 * LINES - 1 - n }];
    for (n, o) in out.iter_mut().enumerate() {
        let y = if n < 64 { z[n + 64] } else { -z[191 - n] };
        *o = overlap[n] + window(n) * y;
    }
    for (n, o) in overlap.iter_mut().enumerate() {
        let m = n + LINES;
        let y = if m < 192 { -z[191 - m] } else { -z[m - 192] };
        *o = window(m) * y;
    }
}

/// Spectra to transform: random lines from tiny to huge, zeros of either sign alone and mixed in,
/// and subnormal values.
fn spectra() -> Vec<[f32; LINES]> {
    let mut state = 5u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state
    };
    let mut out = vec![[0.0; LINES], [-0.0; LINES], [1e-42; LINES], [-3e38; LINES]];
    for i in 0..300 {
        out.push(std::array::from_fn(|_| {
            let r = next();
            let v = (r >> 8) as f32 / 16_777_216.0 - 0.5;
            match (i % 6, r & 7) {
                (0, 0..=5) => 0.0,
                (0, _) => -0.0,
                (1, _) => v * 1e-40,
                (2, _) => v * 1e30,
                (3, 0) => -0.0,
                _ => v * f32::powi(10.0, (r % 13) as i32 - 9),
            }
        }));
    }
    out
}

/// The DCT-IV gives its twin's lines bit for bit, the sign of zero included.
#[test]
fn dct4_is_its_twin_bit_for_bit() {
    let synthesis = Synthesis::new(1);
    for x in spectra() {
        let mut z = [1.0; LINES];
        dct4(&synthesis.cosines, &x, &mut z);
        assert_eq!(
            z.map(f32::to_bits),
            dct4_by_rows(&x).map(f32::to_bits),
            "{x:?}"
        );
    }
}

/// The overlap-add gives its twin's samples and overlap bit for bit.
#[test]
fn overlap_add_is_its_twin_bit_for_bit() {
    let all = spectra();
    let (mut overlap, mut twin) = ([0.0; LINES], [0.0; LINES]);
    for z in &all {
        let (mut out, mut want) = ([0.0; LINES], [0.0; LINES]);
        overlap_add(z, &mut out, &mut overlap);
        overlap_add_by_samples(z, &mut want, &mut twin);
        assert_eq!(out.map(f32::to_bits), want.map(f32::to_bits));
        assert_eq!(overlap.map(f32::to_bits), twin.map(f32::to_bits));
    }
}
