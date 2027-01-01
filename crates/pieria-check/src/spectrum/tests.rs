use std::f32::consts::TAU;

use super::*;

fn noise(len: usize, mut state: u32) -> Vec<f32> {
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state as i32 as f32 / i32::MAX as f32
        })
        .collect()
}

#[test]
fn power_lies_where_the_tones_are() {
    let t = Transform::new(1024);
    let tone = |bin: f32, level: f32| -> Vec<f32> {
        (0..1024)
            .map(|i| level * (TAU * bin * i as f32 / 1024.0).sin())
            .collect()
    };
    let (a, b) = (tone(100.0, 1.0), tone(300.0, 0.5));
    let mut power = vec![0.0; 513];
    t.add_power([&a, &b], &[1.0; 1024], &mut power);
    // A sine's power sits in its bin: (level · N/2)².
    assert!((power[100] / 262_144.0 - 1.0).abs() < 1e-3);
    assert!((power[300] / 65_536.0 - 1.0).abs() < 1e-3);
    let rest: f64 = power.iter().sum::<f64>() - power[100] - power[300];
    assert!(rest < 1.0, "{rest}");
}

#[test]
fn a_moved_copy_fits_at_its_move() {
    let t = Transform::new(4096);
    let whole = noise(4000, 5);
    for later in [0, 1, 37, 500] {
        // `b` holds what `a` does, `later` samples earlier in its own time.
        let (a, b) = (&whole[..3000], &whole[later..3000 + later]);
        let fit = t.correlate(&t.real(a), &t.real(b), 600);
        let best = (0..fit.len()).max_by(|&i, &j| fit[i].total_cmp(&fit[j]));
        assert_eq!(best, Some(600 + later));
        let slow: f32 = b.iter().zip(&a[later..]).map(|(x, y)| x * y).sum();
        assert!((fit[600 + later] - slow).abs() < 0.05, "{slow}");
    }
}
