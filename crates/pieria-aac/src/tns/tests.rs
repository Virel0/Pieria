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

/// The filter as it ran before its history was kept in a fixed array: a history as long as the
/// order, shifted by its length, and predictor coefficients built in a vector.
fn reference(lines: &mut [f32], k: &[f32], down: bool) {
    let mut a: Vec<f32> = Vec::new();
    for (m, &km) in k.iter().enumerate() {
        let before = a.clone();
        for (i, ai) in a.iter_mut().enumerate() {
            *ai += km * before[m - 1 - i];
        }
        a.push(km);
    }
    let mut history = [0.0f32; MAX_ORDER];
    let order = a.len();
    let mut step = |x: &mut f32| {
        let mut y = *x;
        for (ai, h) in a.iter().zip(&history) {
            y -= ai * h;
        }
        history.copy_within(0..order.saturating_sub(1), 1);
        history[0] = y;
        *x = y;
    };
    if down {
        lines.iter_mut().rev().for_each(&mut step);
    } else {
        lines.iter_mut().for_each(&mut step);
    }
}

#[test]
fn every_order_gives_the_bits_it_gave_before() {
    let mut state = 0x2545_f491u32;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    for order in 1..=MAX_ORDER {
        for down in [false, true] {
            // Reflection coefficients from both tables, and lines of every size and sign,
            // zeros of both signs among them.
            let k: Vec<f32> = (0..order)
                .map(|_| {
                    let r = next() as usize;
                    if r.is_multiple_of(2) {
                        tables::TNS_3[r / 2 % tables::TNS_3.len()]
                    } else {
                        tables::TNS_4[r / 2 % tables::TNS_4.len()]
                    }
                })
                .collect();
            let lines: Vec<f32> = (0..1024)
                .map(|_| match next() % 8 {
                    0 => 0.0,
                    1 => -0.0,
                    _ => (next() as i32) as f32 / 65536.0,
                })
                .collect();
            let (mut got, mut want) = (lines.clone(), lines);
            run(&mut got, &predictor(&k), down);
            reference(&mut want, &k, down);
            let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(&got), bits(&want), "order {order}, down {down}");
        }
    }
}
