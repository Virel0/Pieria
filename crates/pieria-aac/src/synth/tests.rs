use super::*;

#[test]
fn windows_meet_princen_bradley() {
    let s = shared();
    for halves in [&s.long, &s.short] {
        for h in halves {
            for (a, b) in h.iter().zip(h.iter().rev()) {
                assert!((a * a + b * b - 1.0).abs() < 1e-6);
            }
        }
    }
}

#[test]
fn a_long_line_decodes_as_its_windowed_cosine() {
    // Line 3 at 1.0, sine windows: w(n) cos(2 pi / N (n + N/4 + 1/2) (k + 1/2)), N = 2048,
    // first half now and second half from the next frame (docs/observations/aac-tables.md).
    let mut synth = Synth::default();
    let mut spectrum = [0.0f32; 1024];
    spectrum[3] = 1.0;
    let (mut first, mut second) = ([0.0f32; 1024], [0.0f32; 1024]);
    synth.run(&spectrum, 0, 0, &mut first);
    synth.run(&[0.0; 1024], 0, 0, &mut second);
    for n in 0..2048 {
        let x = n as f64;
        let want = (std::f64::consts::PI * (x + 0.5) / 2048.0).sin()
            * (2.0 * std::f64::consts::PI / 2048.0 * (x + 512.5) * 3.5).cos();
        let got = if n < 1024 { first[n] } else { second[n - 1024] };
        assert!((f64::from(got) - want).abs() < 1e-5, "{n}");
    }
}

#[test]
fn short_windows_sit_448_plus_128_apart() {
    let mut synth = Synth::default();
    let mut spectrum = [0.0f32; 1024];
    spectrum[5 * 128] = 1.0;
    let (mut first, mut second) = ([0.0f32; 1024], [0.0f32; 1024]);
    synth.run(&spectrum, 2, 0, &mut first);
    synth.run(&[0.0; 1024], 0, 0, &mut second);
    let all: Vec<f32> = first.iter().chain(&second).copied().collect();
    let at = 448 + 128 * 5;
    assert!(all[..at].iter().chain(&all[at + 256..]).all(|&y| y == 0.0));
    assert!(all[at..at + 256].iter().any(|&y| y != 0.0));
}
