use super::{Target, search};
use crate::inter::{Reference, predict};

/// A smooth pattern, so that a fraction of a sample moves it measurably.
fn pattern(x: f64, y: f64) -> u16 {
    (128.0 + 60.0 * (x * 0.21).sin() * (y * 0.17).cos() + 30.0 * ((x + y) * 0.09).sin()) as u16
}

#[test]
fn a_moved_pattern_is_found_to_a_quarter_sample() {
    let (w, h) = (96usize, 96usize);
    let plane = |dx: f64, dy: f64| -> Vec<u16> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| pattern(x as f64 + dx, y as f64 + dy)))
            .collect()
    };
    let chroma = vec![128; (w / 2) * (h / 2)];
    let planes = [plane(0.0, 0.0), chroma.clone(), chroma];
    let r = Reference::new(&planes, w, h).unwrap();
    // The current frame is the reference sampled 5.5 samples right and 2.25 down, so the
    // block at 40, 40 predicts best from 5.5, 2.25 away: a vector of 18 rows, 44 columns.
    let current = plane(5.5, 2.25);
    let source: Vec<i32> = (40..56)
        .flat_map(|y| {
            current[y * w + 40..y * w + 56]
                .iter()
                .map(|&s| i32::from(s))
        })
        .collect();
    let t = Target {
        source: &source,
        x: 40,
        y: 40,
        n: 16,
        frame: (w, h),
        bit_depth: 8,
    };
    let mv = search(&r, &t, &[[0, 0]], 0.0);
    assert!((mv[0] - 18).abs() <= 2 && (mv[1] - 44).abs() <= 2, "{mv:?}");
    assert!(mv.iter().all(|v| v % 2 == 0), "quarter samples: {mv:?}");
    // And it predicts the block better than the whole-sample vector nearest the truth.
    let sad = |mv: [i32; 2]| {
        let mut out = vec![0; 256];
        predict(&r, 0, 40, 40, 16, 16, mv, 8, &mut out);
        out.iter()
            .zip(&source)
            .map(|(a, b)| (a - b).abs())
            .sum::<i32>()
    };
    assert!(sad(mv) < sad([16, 48]));
}

#[test]
fn vectors_stay_within_the_specification_s_range() {
    // A 4096-wide ramp whose best match for an 8 × 8 block at the left edge lies past the right
    // edge, where the clamped reference repeats the last column: from [0, 16000] the search
    // pulls right, but no component may reach 1 << 14 (is_mv_valid, 6.10.25).
    let (w, h) = (4096usize, 8usize);
    let luma: Vec<u16> = (0..h)
        .flat_map(|_| (0..w).map(|x| (x / 16) as u16))
        .collect();
    let chroma = vec![128; (w / 2) * (h / 2)];
    let planes = [luma, chroma.clone(), chroma];
    let r = Reference::new(&planes, w, h).unwrap();
    let source = vec![255; 64];
    let t = Target {
        source: &source,
        x: 0,
        y: 0,
        n: 8,
        frame: (w, h),
        bit_depth: 8,
    };
    let mv = search(&r, &t, &[[0, 16000]], 0.0);
    assert!(mv.iter().all(|v| v.abs() < 1 << 14), "{mv:?}");
}
