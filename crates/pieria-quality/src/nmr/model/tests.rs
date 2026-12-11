use super::*;

/// Samples from a fixed sequence, between −`level` and `level`.
fn noise(len: usize, level: f64, seed: u64) -> Vec<f64> {
    crate::nmr::tests::samples(len, 1.0, seed)
        .into_iter()
        .map(|s| level * f64::from(s))
        .collect()
}

#[test]
fn window_is_the_symmetric_hann() {
    let model = Model::new(44_100);
    for (n, &w) in model.window.iter().enumerate() {
        let want = 0.5 - 0.5 * (2.0 * PI * n as f64 / 511.0).cos();
        assert!((w - want).abs() < 1e-15, "{n}: {w} {want}");
    }
    assert_eq!(model.window[0], 0.0);
    assert_eq!(model.window[0], model.window[511]);
}

#[test]
fn power_is_the_dft_energy() {
    let model = Model::new(48_000);
    let x = noise(SIZE, 0.5, 3);
    let power = model.power(x.iter().copied(), &mut Work::default());
    for (k, &p) in power.iter().enumerate() {
        let (mut re, mut im) = (0.0, 0.0);
        for (n, (&x, &w)) in x.iter().zip(&model.window).enumerate() {
            let a = -2.0 * PI * (k * n) as f64 / SIZE as f64;
            re += x * w * a.cos();
            im += x * w * a.sin();
        }
        let want = re * re + im * im;
        assert!((p - want).abs() <= 1e-5 * want.max(1.0), "{k}: {p} {want}");
    }
}

#[test]
fn bins_fall_in_bands_by_their_lower_edge() {
    let model = Model::new(44_100);
    // Bin 1 is at 86 Hz, bin 2 at 172 Hz, bin 256 at 22,050 Hz.
    assert_eq!((model.band[0], model.band[1], model.band[2]), (0, 0, 1));
    assert_eq!(model.band[256], 25);
    // 12 kHz is bin 128 at 48 kHz exactly: the band starting there takes it.
    let model = Model::new(48_000);
    assert_eq!((model.band[127], model.band[128]), (22, 23));
    assert_eq!(model.band[256], 25);
}

#[test]
fn a_band_with_no_bin_has_no_ratio() {
    // At 96 kHz bins are 187.5 Hz apart: none from 200 to 300 Hz.
    let model = Model::new(96_000);
    assert!(!model.band.contains(&2));
    assert_eq!(
        model.floor[2],
        model.floor.iter().copied().fold(0.0, f64::max)
    );
    let r = noise(SIZE, 0.3, 1);
    let o = noise(SIZE, 0.3, 2);
    let ratios = model
        .frame(r.iter().copied(), o.iter().copied(), &mut Work::default())
        .unwrap();
    assert_eq!(ratios[2], 0.0);
    assert!(ratios[1] > 0.0 && ratios[3] > 0.0, "{ratios:?}");
}

#[test]
fn spreading_falls_25_db_upward_and_15_downward() {
    let model = Model::new(44_100);
    let db = |v: f64| 10.0 * v.log10();
    assert_eq!(model.spread[5][5], 1.0);
    // Band 5's mask from band 4, below it, and from band 7, above it.
    assert!((db(model.spread[5][4]) + 25.0).abs() < 1e-12);
    assert!((db(model.spread[5][7]) + 30.0).abs() < 1e-12);
}

#[test]
fn threshold_in_quiet_is_lowest_near_3_khz() {
    let model = Model::new(44_100);
    let quietest = (0..BAND_COUNT)
        .min_by(|&a, &b| model.floor[a].total_cmp(&model.floor[b]))
        .unwrap();
    // Terhardt's curve dips below 0 dB SPL between about 2 and 5 kHz.
    assert!((2000..5000).contains(&BANDS[quietest]), "{quietest}");
    // At 86 Hz, the lowest bin's, it is about 30 dB higher.
    assert!(model.floor[0] > 1e3 * model.floor[quietest]);
}

#[test]
fn a_silent_reference_isnt_counted() {
    let model = Model::new(44_100);
    let quiet = vec![1e-6; SIZE];
    let loud = noise(SIZE, 0.5, 4);
    let mut work = Work::default();
    let frame = model.frame(quiet.iter().copied(), loud.iter().copied(), &mut work);
    assert_eq!(frame, None);
    assert!(
        model
            .frame(loud.iter().copied(), quiet.iter().copied(), &mut work)
            .is_some()
    );
}

#[test]
fn ratios_grow_with_the_noise_energy() {
    let model = Model::new(44_100);
    let r = noise(SIZE, 0.3, 5);
    let e = noise(SIZE, 0.01, 6);
    let mut work = Work::default();
    let mut with = |g: f64| {
        let o: Vec<f64> = r.iter().zip(&e).map(|(r, e)| r + g * e).collect();
        model
            .frame(r.iter().copied(), o.iter().copied(), &mut work)
            .unwrap()
    };
    let (one, two) = (with(1.0), with(2.0));
    for (a, b) in one.iter().zip(&two) {
        // Twice the error is four times its energy, to within the FFT's 32-bit rounding.
        assert!((b / a - 4.0).abs() < 1e-4, "{a} {b}");
    }
}
