use super::*;

fn predictor(order: usize, shift: u32, newest_first: &[i32]) -> Predictor {
    let mut coefficients = [0; 32];
    for (c, &v) in coefficients.iter_mut().zip(newest_first.iter().rev()) {
        *c = v;
    }
    Predictor {
        coefficients,
        order,
        shift,
    }
}

#[test]
fn extends_from_any_width() {
    assert_eq!(extend(0x1_8000, 16), -32768);
    assert_eq!(extend(0x7FFF, 16), 32767);
    assert_eq!(extend(-1, 32), -1);
    assert_eq!(extend(0x10_0000, 21), -0x10_0000);
}

#[test]
fn order_0_keeps_the_residuals_and_31_sums_them() {
    let mut samples = [5, -3, 70_000, 2];
    unpredict(&mut samples, &mut predictor(0, 9, &[]), 16);
    assert_eq!(samples, [5, -3, 4464, 2]);
    let mut samples = [5, -3, 4, 2];
    unpredict(&mut samples, &mut predictor(31, 9, &[1000; 31]), 16);
    assert_eq!(samples, [5, 2, 6, 8]);
}

#[test]
fn predicts_from_the_samples_before_relative_to_the_oldest() {
    // Order 1, coefficient 1.0 at shift 7: each sample predicted as the one before, so a ramp
    // rising by 5 a sample has residuals of 5. Each positive error moves the coefficient
    // against the sign of the oldest sample less the newest, here up by one.
    let mut p = predictor(1, 7, &[128]);
    let mut samples = [10, 5, 5, 5, 5];
    unpredict(&mut samples, &mut p, 16);
    assert_eq!(samples, [10, 15, 20, 25, 30]);
    assert_eq!(p.coefficients[0], 131);
    // A residual of 0 leaves it.
    let mut p = predictor(1, 7, &[128]);
    let mut samples = [10, 5, 0];
    unpredict(&mut samples, &mut p, 16);
    assert_eq!(samples, [10, 15, 15]);
    assert_eq!(p.coefficients[0], 128);
}
