use super::*;
use crate::synth::Synth;

/// A signal of two tones and a click.
fn signal(len: usize) -> Vec<f32> {
    (0..len)
        .map(|n| {
            let t = n as f32;
            0.4 * (t * 0.031).sin() + 0.2 * (t * 0.47).cos() + if n == 5000 { 0.5 } else { 0.0 }
        })
        .collect()
}

#[test]
fn long_lines_are_the_direct_sum_over_512() {
    let x = signal(2048);
    let mut t = Transform::default();
    let mut out = [0.0f32; 1024];
    for sequence in [LONG, START, STOP] {
        t.long(&x, sequence, &mut out);
        let m = 1024.0f64;
        for k in [0usize, 1, 7, 100, 511, 1023] {
            let direct: f64 = (0..2048)
                .map(|n| {
                    let phase =
                        std::f64::consts::PI / m * (n as f64 + 0.5 + m / 2.0) * (k as f64 + 0.5);
                    f64::from(x[n]) * f64::from(long_window(sequence, n)) * phase.cos()
                })
                .sum::<f64>()
                / 512.0;
            assert!((f64::from(out[k]) - direct).abs() < 1e-4, "{sequence} {k}");
        }
    }
}

/// Transforms `x` frame by frame with `sequences` and decodes the lines with the decoder's
/// synthesis; gives the decoded samples, one frame behind.
fn round_trip(x: &[f32], sequences: &[u8]) -> Vec<f32> {
    let mut t = Transform::default();
    let mut synth = Synth::default();
    let mut padded = vec![0.0f32; 1024];
    padded.extend_from_slice(x);
    padded.resize(1024 * (sequences.len() + 1), 0.0);
    let mut out = Vec::new();
    for (f, &sequence) in sequences.iter().enumerate() {
        let span = &padded[1024 * f..1024 * f + 2048];
        let mut lines = [0.0f32; 1024];
        if sequence == SHORT {
            t.short(span, &mut lines);
            // The decoder's dequantizer makes short windows' lines eight times larger.
            for l in &mut lines {
                *l *= crate::tables::SHORT_GAIN;
            }
        } else {
            t.long(span, sequence, &mut lines);
        }
        let mut pcm = [0.0f32; 1024];
        synth.run(&lines, sequence, SHAPE as u8, &mut pcm);
        out.extend_from_slice(&pcm);
    }
    out
}

#[test]
fn every_sequence_decodes_back_to_the_input_a_frame_late() {
    let x = signal(9 * 1024);
    let sequences = [
        LONG, LONG, START, SHORT, SHORT, STOP, START, SHORT, STOP, LONG,
    ];
    let y = round_trip(&x, &sequences);
    // Frame f decodes samples 1024 (f - 1) on.
    for n in 0..x.len() {
        assert!(
            (y[n + 1024] - x[n]).abs() < 2e-5,
            "{n}: {} {}",
            y[n + 1024],
            x[n]
        );
    }
    assert!(y[..1024].iter().all(|v| v.abs() < 1e-6));
}
