//! Runs pieria-opus's fast parts beside their plain twins on any bytes and checks they agree:
//! the PVQ walk that turns a codeword index into pulses, four steps at a time with closed forms
//! at the end, against the walk one step per pulse in every dimension, exactly, for the
//! dimensions, pulses and index the first bytes give; and the inverse FFT, four values at a
//! time, against its definition in `f64` on values the rest gives, within single precision's
//! error.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_opus::fuzzing::{fft, pulses};

/// A finite `f32` from four bytes, kept within a range real coefficients reach.
fn value(bytes: &[u8]) -> f32 {
    let mut word = [0u8; 4];
    for (w, b) in word.iter_mut().zip(bytes) {
        *w = *b;
    }
    let v = f32::from_le_bytes(word);
    if v.is_finite() { v.clamp(-1e9, 1e9) } else { 0.0 }
}

fuzz_target!(|data: &[u8]| {
    let [n, k, i0, i1, i2, i3, rest @ ..] = data else {
        return;
    };
    let n = 1 + usize::from(*n) % 176;
    let k = usize::from(*k) % 129;
    let index = u32::from_le_bytes([*i0, *i1, *i2, *i3]);
    if let Some([fast, plain]) = pulses(n, k, index) {
        assert_eq!(fast, plain, "{n} dimensions, {k} pulses, index {index}");
    }
    let values: Vec<f32> = rest.chunks(4).map(value).collect();
    let (fast, direct) = fft(usize::from(data[0]), &values);
    // Each output sums every input through about nine stages of rounding, so its error stays
    // within a few hundred single-precision steps of the inputs' total size.
    let size: f64 = values.iter().map(|v| f64::from(v.abs())).sum::<f64>() + 1e-30;
    for (k, (&(re, im), &(want_re, want_im))) in fast.iter().zip(&direct).enumerate() {
        let error = (f64::from(re) - want_re).abs().max((f64::from(im) - want_im).abs());
        assert!(error <= 3e-5 * size, "bin {k}: {error} for inputs of size {size}");
    }
});
