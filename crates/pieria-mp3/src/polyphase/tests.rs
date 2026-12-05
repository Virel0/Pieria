use super::*;

#[test]
fn dct_matches_its_definition() {
    let mut x = [0.0f32; 32];
    for (k, v) in x.iter_mut().enumerate() {
        *v = ((k * 7 + 3) % 11) as f32 - 5.0;
    }
    let input = x;
    dct32(&mut x);
    for (u, got) in x.iter().enumerate() {
        let want: f64 = input
            .iter()
            .enumerate()
            .map(|(k, v)| f64::from(*v) * (PI / 32.0 * (k as f64 + 0.5) * u as f64).cos())
            .sum();
        assert!((f64::from(*got) - want).abs() < 1e-4, "{u}: {got} {want}");
    }
}

#[test]
fn filters_a_subband_sample_as_the_form_says() {
    // One sample of 1 in subband 3 at the first slot: the output over 16 slots is
    // h(n) cos(pi/32 (3 + 1/2)(n + 16)).
    let mut bank = Polyphase::default();
    let mut out = vec![0.0f32; 512];
    for (t, chunk) in out.as_chunks_mut::<32>().0.iter_mut().enumerate() {
        let mut s = [0.0f32; 32];
        if t == 0 {
            s[3] = 1.0;
        }
        bank.slot(&s, chunk);
    }
    for (n, got) in out.iter().enumerate() {
        let h = f64::from(SYNTHESIS_WINDOW[n]) / 65536.0;
        let want = h * (PI / 32.0 * 3.5 * (n as f64 + 16.0)).cos();
        assert!((f64::from(*got) - want).abs() < 1e-5, "{n}: {got} {want}");
    }
}
