use super::*;

#[test]
fn the_code_books_hold_what_d_10_says() {
    // D.10.1's own example: the first entry's first element is 9928, 1.2119140625 once over
    // 2^13.
    assert_eq!(ADPCM[0][0], 9928);
    assert_eq!(coefficients(0)[0], 9928);
    assert_eq!(f32::from(coefficients(0)[0]) / 8192.0, 1.211_914_1);
    // A few entries as measured (docs/observations/dts-tables.md): the first and last of each
    // book; the first vector is silence.
    assert_eq!(ADPCM[0], [9928, -2618, -1093, -1263]);
    assert_eq!(ADPCM[4095], [8538, -6997, 5309, 453]);
    assert_eq!(HIGH_FREQUENCY[0], [0; 32]);
    assert_eq!(HIGH_FREQUENCY[1][..4], [-4, -2, 2, 1]);
}

/// A channel of zeros but for `values` in subband 3 from slot 0.
fn channel(values: &[f32]) -> [[f32; BANDS]; SLOTS] {
    let mut out = [[0.0; BANDS]; SLOTS];
    for (slot, &v) in out.iter_mut().zip(values) {
        slot[3] = v;
    }
    out
}

#[test]
fn prediction_adds_the_four_samples_before() {
    // C.3.3 with coefficients 0.5, 0.25, 0, −0.125 on a residual of 8, 0, 0, 0, 0, 0: each
    // sample is its residual plus the prediction from the reconstructed ones before.
    let c = [4096, 2048, 0, -1024];
    let before = [[0.0; ORDER]; BANDS];
    let mut out = channel(&[8.0]);
    inverse(&mut out, &before, 3, 0, 6, c);
    let mut want = [0.0f32; 6];
    for m in 0..6 {
        let x = |k: usize| if m >= k { want[m - k] } else { 0.0 };
        want[m] = if m == 0 { 8.0 } else { 0.0 } + 0.5 * x(1) + 0.25 * x(2) - 0.125 * x(4);
    }
    for (m, w) in want.iter().enumerate() {
        assert_eq!(out[m][3], *w, "slot {m}");
    }
    // Other subbands, and slots past the six, are left alone.
    assert!(out.iter().all(|s| s[2] == 0.0 && s[4] == 0.0));
    assert!(out[6..].iter().all(|s| s[3] == 0.0));
}

#[test]
fn the_first_slots_take_the_frame_before() {
    // Slot 0 predicts from history slots 3, 2, 1 and 0 (the newest last), slot 1 from slot 0
    // and history 3, 2, 1; coefficients 1, 2, 3 and 3.5.
    let mut before = [[0.0; ORDER]; BANDS];
    before[3] = [1000.0, 100.0, 10.0, 1.0];
    let mut out = channel(&[0.0, 0.0]);
    inverse(&mut out, &before, 3, 0, 2, [8192, 16384, 24576, 28672]);
    let first = 1.0 + 2.0 * 10.0 + 3.0 * 100.0 + 3.5 * 1000.0;
    assert_eq!(out[0][3], first);
    assert_eq!(out[1][3], first + 2.0 * 1.0 + 3.0 * 10.0 + 3.5 * 100.0);
}

#[test]
fn prediction_stays_within_24_bits() {
    // A predictor that doubles the last sample would grow without end; it stops at 2^23.
    let before = [[0.0; ORDER]; BANDS];
    let mut out = channel(&[1.5e6, 0.0, 0.0, 0.0, -9e6]);
    inverse(&mut out, &before, 3, 0, 4, [16384, 0, 0, 0]);
    assert_eq!(out[3][3], 8_388_607.0);
    inverse(&mut out, &before, 3, 4, 1, [0; 4]);
    assert_eq!(out[4][3], -8_388_608.0);
}

#[test]
fn vectors_fill_the_subframe_scaled() {
    // D.10.2: the elements over 2^4, times the scale factor, for as many slots as the
    // subframe has.
    let mut out = [[0.0; BANDS]; SLOTS];
    vector(&mut out, 7, 8, 16, 5, 32);
    for (t, slot) in out.iter().enumerate() {
        for (n, &x) in slot.iter().enumerate() {
            let want = if n == 7 && (8..24).contains(&t) {
                f32::from(HIGH_FREQUENCY[5][t - 8]) * 2.0
            } else {
                0.0
            };
            assert_eq!(x, want, "slot {t} band {n}");
        }
    }
}

#[test]
fn the_last_four_slots_are_kept() {
    let mut subbands = Box::new([[[0.0; BANDS]; SLOTS]; CHANNELS]);
    for (t, slot) in subbands[2].iter_mut().enumerate() {
        slot[9] = t as f32;
    }
    let mut history = [[[7.0; ORDER]; BANDS]; CHANNELS];
    keep(&subbands, 40, &mut history);
    assert_eq!(history[2][9], [36.0, 37.0, 38.0, 39.0]);
    assert_eq!(history[0][0], [0.0; ORDER]);
}
