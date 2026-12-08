//! Runs pieria-opus's code fused for FMA beside its twin on any bytes and checks they agree
//! within the tolerances `pieria_opus::fuzzing` states and justifies (`docs/decisions/simd.md`):
//! with the first byte's top bit clear, CELT frames decoded as `opus_celt` decodes them; with it
//! set, the spreading rotation of a shape the rest gives. Where the processor doesn't run the
//! fused code, only the twin runs. A NaN equals any NaN, though neither path makes one from a
//! finite input.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_opus::fuzzing::{SPREAD_TOLERANCE, SYNTHESIS_TOLERANCE, celt_twins, spread};

/// The largest difference between `fused` and `twin`, a NaN against a NaN counting as none;
/// infinite where one is NaN and the other isn't, or their lengths differ.
fn largest_difference(fused: &[f32], twin: &[f32]) -> f64 {
    if fused.len() != twin.len() {
        return f64::INFINITY;
    }
    fused.iter().zip(twin).fold(0.0, |worst, (&a, &b)| match (a.is_nan(), b.is_nan()) {
        (true, true) => worst,
        (false, false) => worst.max((f64::from(a) - f64::from(b)).abs()),
        _ => f64::INFINITY,
    })
}

fuzz_target!(|data: &[u8]| {
    let Some((&setup, rest)) = data.split_first() else {
        return;
    };
    if setup & 0x80 == 0 {
        let n = 120 << (setup & 3);
        let stream = 1 + usize::from(setup >> 2 & 1);
        let channels = 1 + usize::from(setup >> 3 & 1);
        let end = [13, 17, 19, 21][usize::from(setup >> 4 & 3)];
        let frames: Vec<&[u8]> = rest.split(|&b| b == 0xfe).take(16).collect();
        if let (Some(fused), twin) = celt_twins(&frames, n, channels, stream, end) {
            let peak = twin.iter().fold(0.0, |m: f64, &v| m.max(f64::from(v.abs())));
            let d = largest_difference(&fused, &twin);
            assert!(d <= SYNTHESIS_TOLERANCE * peak, "{d} for a peak of {peak}");
        }
        return;
    }
    let [k, blocks, more @ ..] = rest else {
        return;
    };
    let x: Vec<f32> = more
        .as_chunks::<2>()
        .0
        .iter()
        .take(176)
        .map(|&b| f32::from(i16::from_le_bytes(b)) / 32768.0)
        .collect();
    let k = usize::from(*k) % (x.len() / 2 + 1);
    let blocks = 1 << (blocks & 3);
    let (up, setting) = (setup & 0x40 != 0, u32::from(setup & 3));
    if let (Some(fused), twin) = spread(&x, up, blocks, k, setting) {
        let norm = x.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>().sqrt();
        let d = largest_difference(&fused, &twin);
        assert!(d <= SPREAD_TOLERANCE * norm, "{d} for a norm of {norm}");
    }
});
