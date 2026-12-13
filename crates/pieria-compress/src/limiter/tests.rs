use super::*;

/// `x` through a limiter at `rate` with `ceiling`, in blocks of 1,000, one channel.
fn limit(x: &[f32], rate: u32, ceiling: f32) -> Vec<f32> {
    let mut l = Limiter::new(rate, 1, ceiling);
    let mut out = Vec::new();
    for block in x.chunks(1000) {
        l.push(block, block.len(), &mut out);
    }
    l.finish(&mut out);
    out
}

#[test]
fn passes_what_stays_under_the_ceiling_delayed_by_nothing() {
    let x: Vec<f32> = (0..48_000).map(|n| 0.5 * (n as f32 * 0.01).sin()).collect();
    let y = limit(&x, 48_000, 0.8);
    assert_eq!(y.len(), x.len());
    for (a, b) in x.iter().zip(&y) {
        assert!((a - b).abs() < 1e-6, "{a} {b}");
    }
}

#[test]
fn holds_bursts_under_the_ceiling() {
    // Quiet noise-like tone with loud bursts of a 3 kHz sine every half second.
    let x: Vec<f32> = (0..48_000)
        .map(|n| {
            let t = n as f32 / 48_000.0;
            let burst = if (n % 24_000) < 200 { 1.6 } else { 0.0 };
            0.05 * (t * 700.0).sin() + burst * (t * 3000.0 * std::f32::consts::TAU).sin()
        })
        .collect();
    let y = limit(&x, 48_000, 0.8);
    assert_eq!(y.len(), x.len());
    let peak = y.iter().fold(0f32, |m, &v| m.max(v.abs()));
    assert!(peak <= 0.8 + 1e-4, "{peak}");
    // Away from the bursts, the gain is nearly back to 1: a tenth of a second's release.
    let (a, b) = (x[23_000], y[23_000]);
    assert!((a - b).abs() < 0.01 * a.abs().max(0.01), "{a} {b}");
}

#[test]
fn limits_every_channel_by_the_loudest() {
    // Two channels, the burst in the second only, in blocks of 1,024: both come down together,
    // and the quiet first channel comes out as it went in away from the burst.
    let len = 48_000;
    let mut planar = vec![0f32; 2 * len];
    for n in 0..len {
        planar[n] = 0.05 * (n as f32 * 0.03).sin();
        let burst = if (5_000..5_200).contains(&n) {
            1.6
        } else {
            0.0
        };
        planar[len + n] = burst * (n as f32 * 0.4).sin();
    }
    let mut l = Limiter::new(48_000, 2, 0.8);
    let mut out = Vec::new();
    let mut at = 0;
    while at < len {
        let n = 1024.min(len - at);
        let block: Vec<f32> = [&planar[at..at + n], &planar[len + at..len + at + n]].concat();
        let mut part = Vec::new();
        l.push(&block, n, &mut part);
        let got = part.len() / 2;
        out.push(part);
        at += n;
        let _ = got;
    }
    let mut last = Vec::new();
    l.finish(&mut last);
    out.push(last);
    let (mut first, mut second) = (Vec::new(), Vec::new());
    for part in &out {
        let half = part.len() / 2;
        first.extend_from_slice(&part[..half]);
        second.extend_from_slice(&part[half..]);
    }
    assert_eq!(first.len(), len);
    assert!(second.iter().all(|v| v.abs() <= 0.8 + 1e-4));
    assert!((first[40_000] - planar[40_000]).abs() < 1e-4);
    assert!(first[5_100].abs() < planar[5_100].abs() + 1e-6);
}

#[test]
fn holds_huge_samples_under_the_ceiling_too() {
    // Samples far past anything a file holds, as the fuzz target feeds: the gains' running sum
    // loses the needs of such samples to rounding, and their own need still bounds them.
    let x = [-7.5e-28, 2.1e-43, 2.2e25, 160.1, 4.6e27, 1.8e25];
    let mut l = Limiter::new(8000, 2, 0.129);
    let mut out = Vec::new();
    l.push(&x, 3, &mut out);
    l.finish(&mut out);
    assert_eq!(out.len(), 6);
    assert!(out.iter().all(|v| v.abs() <= 0.129), "{out:?}");
}
