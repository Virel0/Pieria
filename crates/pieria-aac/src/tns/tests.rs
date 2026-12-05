use super::*;

#[test]
fn step_up_recursion() {
    // Order 2: a1 = k1 + k2 k1, a2 = k2.
    let a = predictor(&[0.5, -0.25]);
    assert!((a[0] - (0.5 - 0.125)).abs() < 1e-7 && (a[1] + 0.25).abs() < 1e-7);
}

#[test]
fn order_one_spreads_an_impulse_geometrically() {
    let k = 0.75;
    for down in [false, true] {
        let mut lines = [0.0f32; 8];
        let at = if down { 7 } else { 0 };
        lines[at] = 1.0;
        run(&mut lines, &predictor(&[k]), down);
        for i in 0..8 {
            let n = if down { 7 - i } else { i };
            assert!((lines[n] - (-k).powi(i as i32)).abs() < 1e-6, "{down} {i}");
        }
    }
}

#[test]
fn filters_stop_at_max_sfb_and_the_rate_limit() {
    // 48 kHz long: TNS reaches below band 40; with max_sfb 20 the filter stops at band 20.
    let rate = Rate::new(3).unwrap();
    let info = Info {
        max_sfb: 20,
        groups: [1, 0, 0, 0, 0, 0, 0, 0],
        group_count: 1,
        ..Info::default()
    };
    let mut tns = Tns::default();
    tns.count[0] = 1;
    tns.filters[0][0] = Filter {
        length: 49,
        order: 1,
        down: false,
        coefs: [0.5; MAX_ORDER],
    };
    let mut spectrum = [0.0f32; 1024];
    spectrum[100] = 1.0;
    tns.apply(&mut spectrum, &info, &rate);
    let end = usize::from(rate.long[20]);
    assert!(spectrum[end - 1] != 0.0 && spectrum[end] == 0.0);
}
