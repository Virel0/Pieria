use super::*;

#[test]
fn a_codebook_vector_alone_decodes_in_order() {
    for cb in [NB_MB, WB] {
        for first in [0, 7, 31] {
            let mut indices = [0i32; 17];
            indices[0] = first;
            let nlsf = cb.decode(&indices);
            let order = cb.order;
            assert!(nlsf[..order].windows(2).all(|w| w[0] < w[1]), "{nlsf:?}");
            assert!(nlsf[..order].iter().all(|&n| n > 0));
        }
    }
}

#[test]
fn stabilizing_spaces_crossed_frequencies() {
    let mut nlsf = [0i16; MAX_ORDER];
    let crossed = [
        3000, 2000, 9000, 9001, 15_000, 20_000, 21_000, 25_000, 30_000, 32_767,
    ];
    nlsf[..10].copy_from_slice(&crossed);
    stabilize(&mut nlsf, NB_MB.delta_min, 10);
    let delta = NB_MB.delta_min;
    assert!(i32::from(nlsf[0]) >= i32::from(delta[0]));
    for i in 1..10 {
        assert!(
            i32::from(nlsf[i]) - i32::from(nlsf[i - 1]) >= i32::from(delta[i]),
            "{nlsf:?}"
        );
    }
    assert!(32_768 - i32::from(nlsf[9]) >= i32::from(delta[10]));
}

#[test]
fn even_frequencies_give_a_flat_stable_filter() {
    let mut nlsf = [0i16; MAX_ORDER];
    for (i, n) in nlsf.iter_mut().enumerate().take(16) {
        *n = ((i as i32 + 1) * 32_768 / 17) as i16;
    }
    let a = to_lpc(&nlsf, 16);
    assert!(a.iter().all(|&c| c.abs() < 512), "{a:?}");
    assert!(inverse_pred_gain(&a) > 1 << 29);
}

#[test]
fn an_unstable_filter_has_no_gain() {
    assert_eq!(inverse_pred_gain(&[4096]), 0, "a pole on the unit circle");
    assert_eq!(inverse_pred_gain(&[2048, 2048]), 0, "a DC gain past 1");
    assert!(inverse_pred_gain(&[1000, -500]) > 0);
}

#[test]
fn bandwidth_expansion_shrinks_each_tap_more() {
    let mut a = [4096i16, 4096, 4096];
    bwexpand(&mut a, 58_982);
    assert!(a[0] < 4096 && a[1] < a[0] && a[2] < a[1], "{a:?}");
}
