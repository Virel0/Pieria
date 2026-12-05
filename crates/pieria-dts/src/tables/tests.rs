use super::*;

#[test]
fn scale_factors_grow_by_their_steps() {
    // D.1: 6-bit levels step by about 2.2 dB and 7-bit levels by 1.1 dB, from 1 up; both end
    // at 8317638 (138.4 dB), and every 6-bit level is a 7-bit one.
    for (table, step) in [(&RMS_6[..], 2.2f64), (&RMS_7[..], 1.1)] {
        assert_eq!(table.last(), Some(&8_317_638));
        for pair in table.windows(2) {
            assert!(pair[0] <= pair[1]);
        }
        let top = 20.0 * f64::from(*table.last().unwrap()).log10();
        assert!((top / (table.len() - 1) as f64 - step).abs() < 0.05);
    }
    for (i, level) in RMS_6.iter().enumerate().skip(1) {
        assert!(RMS_7.contains(level), "{i}");
    }
    assert_eq!((RMS_6[40], RMS_7[80], RMS_7[1]), (31623, 31623, 1));
}

#[test]
fn step_sizes_match_their_nominal_values() {
    // D.2.1's nominal step sizes, against the exact ones times 2^22.
    let nominal = [
        0.0, 1.6, 1.0, 0.8, 0.59, 0.50, 0.42, 0.34, 0.19, 0.11, 0.06, 0.035, 0.019, 0.011, 0.0065,
        0.0040, 0.0025, 0.0014, 0.0008, 0.00045, 0.00030, 0.00017, 0.00008, 0.00004, 0.00002,
        0.00001, 0.000005,
    ];
    for (i, (&exact, want)) in STEP.iter().zip(nominal).enumerate() {
        let step = f64::from(exact) / f64::from(1 << 22);
        assert!((step - want).abs() <= want * 0.1, "{i}: {step}");
    }
}

#[test]
fn joint_scales_centre_on_one() {
    assert_eq!(JOINT[64], 1.0);
    assert_eq!(
        (JOINT[0], JOINT[104], JOINT[128]),
        (0.025088, 10.0, 39.8107)
    );
    for pair in JOINT.windows(2) {
        assert!(pair[0] < pair[1]);
    }
    // Above 1 they step by 0.5 dB.
    for (i, &s) in JOINT.iter().enumerate().skip(64) {
        let db = 20.0 * f64::from(s).log10();
        assert!((db - (i as f64 - 64.0) * 0.5).abs() < 1e-3, "{i}");
    }
}
