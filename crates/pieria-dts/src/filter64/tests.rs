use super::*;

/// C.3.6's pseudo-code taken to 64 bands as it reads, in `f64`: a slot's 64 PCM samples from the history of modulated slots `x` (newest first) and the sums `z` it carries.
fn literal(input: &[f32; BANDS], x: &mut Vec<f64>, z: &mut [f64; 2 * BANDS]) -> [f64; BANDS] {
    use std::f64::consts::PI;
    let v = |i: isize| {
        if i < 0 {
            0.0
        } else {
            f64::from(input[i as usize])
        }
    };
    let mut modulated = [0.0; BANDS];
    for k in 0..32 {
        let (mut a, mut b) = (0.0, 0.0);
        for i in 0..32 {
            let ii = i as isize;
            a += (v(2 * ii) + v(2 * ii + 1))
                * ((2 * i + 1) as f64 * (2 * k + 1) as f64 * PI / 128.0).cos();
            b += (v(2 * ii) + v(2 * ii - 1)) * (i as f64 * (2 * k + 1) as f64 * PI / 64.0).cos();
        }
        let kk = (2 * k + 1) as f64;
        modulated[k] = 0.25 / (2.0 * (kk * PI / 256.0).cos()) * (a + b);
        modulated[63 - k] = -0.25 / (2.0 * (kk * PI / 256.0).sin()) * (a - b);
    }
    x.splice(0..0, modulated);
    x.truncate(1024);
    let c = |i: usize| TAPS[i];
    for i in 0..BANDS {
        let k = 63 - i;
        for j in (0..1024).step_by(128) {
            z[i] += c(i + j) * (x[i + j] - x[j + k]);
            z[64 + i] += c(64 + i + j) * (-x[i + j] - x[j + k]);
        }
    }
    let out: [f64; BANDS] = std::array::from_fn(|i| z[i]);
    z.copy_within(64.., 0);
    z[64..].fill(0.0);
    out
}

#[test]
fn the_bank_is_c36_taken_to_64_bands() {
    let m = Modulation::default();
    let mut bank = Synthesis::default();
    let (mut x, mut z) = (vec![0.0; 1024], [0.0; 2 * BANDS]);
    // Pseudo-random slots: 40 of them, through the history.
    let mut seed = 7u64;
    for _ in 0..40 {
        let slot: [f32; BANDS] = std::array::from_fn(|_| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            ((seed >> 40) as f32 - 8_388_608.0) / 8.0
        });
        let mut out = [0.0f32; BANDS];
        bank.run(&m, &[slot], 1.0, &mut out);
        let want = literal(&slot, &mut x, &mut z);
        // The filtering runs in `f32`, so its rounding is relative to the subband samples it
        // sums, up to a million here, not to the output.
        let peak = slot.iter().fold(0.0f64, |m, &v| m.max(f64::from(v).abs()));
        for (o, w) in out.iter().zip(want) {
            assert!((f64::from(*o) - w).abs() <= 1e-7 * peak, "{o} against {w}");
        }
    }
}

#[test]
fn its_taps_are_d9s() {
    // D.9's first and last, and its middle pair, which change sign.
    assert_eq!(TAPS[0], -7.127_938_986_604_169e-8);
    assert_eq!(TAPS[1023], 7.127_938_986_604_169e-8);
    assert_eq!(TAPS[511], -TAPS[512]);
}
