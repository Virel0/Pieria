use super::*;
use crate::celt::mdct::Mdct;

#[test]
fn the_inverse_transform_gives_the_input_back() {
    // Each frame's forward transform, then the decoder's inverse added over the overlap
    // (time-domain aliasing cancellation): every sample two frames cover comes back, at one
    // scale for all.
    for shift in 0..4 {
        let n2 = 960 >> shift;
        let frames = 4;
        let x: Vec<f32> = (0..frames * n2 + OVERLAP)
            .map(|i| ((i * 7919) % 1013) as f32 / 506.0 - 1.0)
            .collect();
        let mut fwd = Forward::new();
        let mut inv = Mdct::new();
        let mut out = vec![0f32; x.len()];
        let mut coefs = vec![0f32; n2];
        for k in 0..frames {
            fwd.forward(&x[k * n2..k * n2 + n2 + OVERLAP], &mut coefs, shift, 1);
            inv.backward_with::<false>(&coefs, &mut out[k * n2..k * n2 + n2 + OVERLAP], shift, 1);
        }
        let scale = f64::from(out[n2]) / f64::from(x[n2]);
        assert!(scale.abs() > 0.1, "shift {shift}: scale {scale}");
        for i in OVERLAP..frames * n2 {
            let want = scale * f64::from(x[i]);
            let got = f64::from(out[i]);
            assert!(
                (got - want).abs() < 1e-4,
                "shift {shift}, sample {i}: {got} for {want}"
            );
        }
    }
}

#[test]
fn a_cosine_lands_in_its_bin() {
    // A cosine at bin k's centre frequency gives its largest coefficient at k or, by its
    // phase against the transform's, next to it.
    let mut fwd = Forward::new();
    let n2 = 960;
    for k in [3usize, 100, 517, 900] {
        let x: Vec<f32> = (0..n2 + OVERLAP)
            .map(|i| (std::f64::consts::PI / n2 as f64 * (k as f64 + 0.5) * i as f64).cos() as f32)
            .collect();
        let mut coefs = vec![0f32; n2];
        fwd.forward(&x, &mut coefs, 0, 1);
        let peak = (0..n2)
            .max_by(|&a, &b| coefs[a].abs().total_cmp(&coefs[b].abs()))
            .unwrap();
        assert!(peak.abs_diff(k) <= 1, "bin {k}: peak at {peak}");
    }
}
