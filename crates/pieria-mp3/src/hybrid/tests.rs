use super::*;

#[test]
fn long_transform_matches_its_definition() {
    let x: Vec<f32> = (0..18).map(|m| ((m * 5 + 1) % 7) as f32 - 3.0).collect();
    let ones = [1.0f32; 36];
    // The same lines in every lane, from no overlap: the first half, then the second.
    let lanes: [V; 18] = std::array::from_fn(|m| [x[m]; 4]);
    let (mut first, mut tail) = ([[0.0f32; 4]; 18], [[0.0f32; 4]; 18]);
    imdct36(&lanes, &ones, &mut first, &mut tail);
    for lane in 0..4 {
        let y: Vec<f32> = first.iter().chain(&tail).map(|v| v[lane]).collect();
        check_long(&x, &y);
    }
}

fn check_long(x: &[f32], y: &[f32]) {
    for (t, got) in y.iter().enumerate() {
        let want: f64 = x
            .iter()
            .enumerate()
            .map(|(m, v)| {
                f64::from(*v) * (PI / 72.0 * (2 * t + 19) as f64 * (2 * m + 1) as f64).cos()
            })
            .sum();
        assert!((f64::from(*got) - want).abs() < 1e-4, "{t}: {got} {want}");
    }
}

#[test]
fn short_transform_matches_its_definition() {
    let x = [1.0f32, -2.0, 0.5, 3.0, 0.0, -1.0];
    let ones = [1.0f32; 12];
    let mut y = [0.0f32; 12];
    imdct12(&x, &ones, &mut y);
    for (t, got) in y.iter().enumerate() {
        let want: f64 = x
            .iter()
            .enumerate()
            .map(|(m, v)| {
                f64::from(*v) * (PI / 24.0 * (2 * t + 7) as f64 * (2 * m + 1) as f64).cos()
            })
            .sum();
        assert!((f64::from(*got) - want).abs() < 1e-4, "{t}: {got} {want}");
    }
}

#[test]
fn windows_overlap_to_one() {
    // Each long window pairs with the next block's: the sine's halves square-sum to one.
    let w = &shapes().long;
    for t in 0..18 {
        let s = w[0][t + 18].powi(2) + w[0][t].powi(2);
        assert!((s - 1.0).abs() < 1e-6);
        assert!((w[1][t] - w[0][t]).abs() < 1e-7);
        assert!((w[3][t + 18] - w[0][t + 18]).abs() < 1e-7);
    }
}
