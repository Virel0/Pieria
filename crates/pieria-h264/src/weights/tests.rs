use super::*;

#[test]
fn dist_scale_factor_follows_8_197_to_8_201() {
    // Halfway between: tb 2, td 4, tx (16384 + 2) / 4 = 4096, (2 × 4096 + 32) >> 6 = 128.
    assert_eq!(dist_scale_factor(2, 0, 4), Some(128));
    assert_eq!(dist_scale_factor(2, 4, 4), None);
    // Beyond the clip of tb and td to −128..127, and of the factor to −1024..1023.
    assert_eq!(dist_scale_factor(1000, 0, 1), Some(1023));
}

#[test]
fn weighting_rounds_and_clips() {
    assert_eq!(one(100, 64, 0, 6), 100);
    assert_eq!(one(100, 32, 10, 5), 110);
    assert_eq!(one(250, 2, 0, 0), 255);
    let w = Weight {
        log_wd: 5,
        w: [32, 32],
        o: [0, 0],
    };
    assert_eq!(two(100, 101, &w), 101);
    let w = Weight {
        log_wd: 0,
        w: [1, 1],
        o: [-3, -4],
    };
    // ((100 + 50 + 1) >> 1) + ((−7 + 1) >> 1) = 75 − 3
    assert_eq!(two(100, 50, &w), 72);
}

#[test]
fn unit_weights_without_offsets_change_nothing() {
    // What motion compensation writes as unweighted (`mc::put`): weights of `1 << logWD` and
    // no offsets, as implicit weights are midway between two references.
    for log_wd in 0..8 {
        let unit = 1 << log_wd;
        let w = Weight {
            log_wd,
            w: [unit, unit],
            o: [0, 0],
        };
        for a in 0..=255u8 {
            assert_eq!(one(a, unit, 0, log_wd), a, "{log_wd} {a}");
            for b in 0..=255u8 {
                let mean = ((u16::from(a) + u16::from(b) + 1) >> 1) as u8;
                assert_eq!(two(a, b, &w), mean, "{log_wd} {a} {b}");
            }
        }
    }
}
