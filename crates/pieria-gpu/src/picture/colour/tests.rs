use super::*;
use crate::picture::reference::{eetf as apply, hlg_scene, pq_eotf};

fn close(a: f64, b: f64, within: f64) -> bool {
    (a - b).abs() <= within
}

#[test]
fn pq_matches_st2084s_known_points() {
    assert_eq!(pq_eotf(0.0), 0.0);
    assert!(close(pq_eotf(1.0), 1.0, 1e-12));
    // 100 and 1,000 cd/m2 as PQ values, as BT.2100 and BT.2390 tabulate them (0.508, 0.752).
    assert!(close(pq_inverse(0.01), 0.508_078, 1e-6));
    assert!(close(pq_inverse(0.1), 0.751_827, 1e-6));
    for e in [0.05, 0.3, 0.58, 0.9] {
        assert!(close(pq_inverse(pq_eotf(e)), e, 1e-12));
    }
}

#[test]
fn hlg_joins_its_two_halves() {
    assert!(close(hlg_scene(0.5), 1.0 / 12.0, 1e-12));
    assert!(close(hlg_scene(0.500_001), 1.0 / 12.0, 1e-6));
    assert!(close(hlg_scene(1.0), 1.0, 1e-6));
    assert_eq!(hlg_gamma(1000.0), 1.2);
}

#[test]
fn the_eetf_keeps_the_middle_and_rolls_off_the_top() {
    let eetf = Eetf::new(0.0, 1000.0, 0.0, 100.0);
    // KS = 1.5 maxLum - 0.5, maxLum = PQ(100) / PQ(1000).
    assert!(close(eetf.max_lum, 0.508_078 / 0.751_827, 1e-5));
    assert!(close(eetf.knee, 1.5 * eetf.max_lum - 0.5, 1e-12));
    let low = pq_inverse(5.0 / 10_000.0);
    assert!(close(apply(&eetf, low), low, 1e-12), "below the knee, 1:1");
    let white = pq_inverse(0.1);
    assert!(
        close(apply(&eetf, white), pq_inverse(0.01), 1e-9),
        "white to white"
    );
    assert!(
        close(apply(&eetf, 1.0), pq_inverse(0.01), 1e-9),
        "brighter clips"
    );
    let mut last = 0.0;
    for i in 0..=100 {
        let out = apply(&eetf, f64::from(i) / 100.0 * white);
        assert!(out >= last, "rises: {i}");
        last = out;
    }
    // A brighter target than the master: nothing to roll off.
    let wide = Eetf::new(0.0, 400.0, 0.0, 1000.0);
    assert!(close(apply(&wide, 0.5), 0.5, 1e-12));
}

#[test]
fn the_eetf_takes_the_masters_black_to_the_targets() {
    let eetf = Eetf::new(0.05, 1000.0, 0.0, 100.0);
    assert!(eetf.min_lum < 0.0);
    let black = apply(&eetf, pq_inverse(0.05 / 10_000.0));
    assert!(close(black, pq_inverse(0.0), 1e-9));
    assert_eq!(pq_eotf(black), 0.0);
}

#[test]
fn turns_bt2020_into_bt709_as_bt2087_does() {
    // BT.2087-0's matrix for linear BT.2020 to BT.709, to four places.
    let expected = [
        [1.6605, -0.5876, -0.0728],
        [-0.1246, 1.1329, -0.0083],
        [-0.0182, -0.1006, 1.1187],
    ];
    let m = bt2020_to_bt709();
    for (row, want) in m.iter().zip(expected) {
        for (got, want) in row.iter().zip(want) {
            assert!(close(*got, want, 5e-5), "{m:?}");
        }
        assert!(close(row.iter().sum(), 1.0, 1e-12), "white stays white");
    }
}

#[test]
fn takes_the_range_from_what_the_stream_says() {
    let none = Light::default();
    assert_eq!(none.range(SDR_WHITE), [0.0, 1000.0]);
    let master = Light {
        mastering_peak: Some(4000.0),
        mastering_black: Some(0.005),
        max_cll: None,
    };
    assert_eq!(master.range(SDR_WHITE), [0.005, 4000.0]);
    let cll = Light {
        max_cll: Some(700.0),
        ..master
    };
    assert_eq!(cll.range(SDR_WHITE), [0.005, 700.0]);
    let past = Light {
        max_cll: Some(9000.0),
        ..master
    };
    assert_eq!(
        past.range(SDR_WHITE),
        [0.005, 4000.0],
        "no brighter than the master"
    );
    let nonsense = Light {
        mastering_peak: Some(0.0),
        mastering_black: Some(50_000.0),
        max_cll: Some(65_535.0),
    };
    assert_eq!(nonsense.range(SDR_WHITE), [0.0, 1000.0]);
}

#[test]
fn names_h273s_code_points() {
    assert_eq!(Matrix::from_h273(1), Some(Matrix::Bt709));
    assert_eq!(Matrix::from_h273(6), Some(Matrix::Bt601));
    assert_eq!(Matrix::from_h273(9), Some(Matrix::Bt2020));
    assert_eq!(Matrix::from_h273(10), None, "constant luminance");
    assert_eq!(Transfer::from_h273(16), Some(Transfer::Pq));
    assert_eq!(Transfer::from_h273(18), Some(Transfer::Hlg));
    assert_eq!(Transfer::from_h273(1), None);
}

#[test]
fn ignores_a_black_or_maxcll_no_hdr_display_has() {
    // An SEI message's 200 to 1,000 cd/m2 (2,000,000 and 10,000,000 in its units): a black
    // past ST 2086's range is taken as 0, as is one at or past SDR white.
    let bright_black = Light {
        mastering_peak: Some(1000.0),
        mastering_black: Some(200.0),
        max_cll: None,
    };
    assert_eq!(bright_black.range(SDR_WHITE), [0.0, 1000.0]);
    let [black, white] = bright_black.range(SDR_WHITE);
    let eetf = Eetf::new(black, white, 0.0, SDR_WHITE);
    assert!(eetf.max_lum > 0.0 && eetf.knee > 0.0, "{eetf:?}");
    let six = Light {
        mastering_black: Some(6.0),
        ..bright_black
    };
    assert_eq!(six.range(SDR_WHITE)[0], 0.0, "past 5 cd/m2");
    for black in [SDR_WHITE, 250.0] {
        let past = Light {
            mastering_black: Some(black),
            ..bright_black
        };
        assert_eq!(
            past.range(SDR_WHITE)[0],
            0.0,
            "at or past SDR white: {black}"
        );
    }
    let five = Light {
        mastering_black: Some(5.0),
        ..bright_black
    };
    assert_eq!(five.range(SDR_WHITE)[0], 5.0);
    assert_eq!(five.range(4.0)[0], 0.0, "at or past the target's white");
    // A MaxCLL below SDR white falls back to the mastering display, then to the default.
    let dim = Light {
        max_cll: Some(50.0),
        ..bright_black
    };
    assert_eq!(dim.range(SDR_WHITE)[1], 1000.0);
    // 150 cd/m2 is below the default SDR white of 203; 203 itself is taken.
    let below = Light {
        max_cll: Some(150.0),
        ..bright_black
    };
    assert_eq!(below.range(SDR_WHITE)[1], 1000.0);
    let at = Light {
        max_cll: Some(SDR_WHITE),
        ..bright_black
    };
    assert_eq!(at.range(SDR_WHITE)[1], SDR_WHITE);
    let alone = Light {
        max_cll: Some(50.0),
        ..Light::default()
    };
    assert_eq!(alone.range(SDR_WHITE)[1], ASSUMED_PEAK);
    assert_eq!(alone.range(40.0)[1], 50.0, "past a dimmer target's white");
}
