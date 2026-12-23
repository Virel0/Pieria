use super::{Spot, Target, refine, search, search_fast};
use crate::inter::{Reference, predict};
use crate::plane::Plane;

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

/// A plane holding `samples`, `w` to a row.
fn plane_of(samples: &[u16], w: usize) -> Plane {
    let mut plane = Plane::new(w, samples.len() / w, 0);
    for (y, line) in samples.chunks(w).enumerate() {
        plane.row_mut(0, y, w).copy_from_slice(line);
    }
    plane
}

#[test]
fn the_fast_search_finds_a_move_and_the_refinement_only_improves_on_it() {
    let (w, h) = (96usize, 96usize);
    let plane = |dx: f64, dy: f64| -> Vec<u16> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| pattern(x as f64 + dx, y as f64 + dy)))
            .collect()
    };
    let chroma = vec![128; (w / 2) * (h / 2)];
    let planes = [plane(0.0, 0.0), chroma.clone(), chroma];
    let r = Reference::new(&planes, w, h).unwrap();
    // Whole samples: 3 right and 2 up is found exactly, and ends the search at once.
    let moved = plane_of(&plane(3.0, -2.0), w);
    let spot = Spot {
        x: 40,
        y: 40,
        n: 16,
        frame: (w, h),
    };
    let found = search_fast(&r, &moved, &spot, (&[[0, 0]], [0, 0]), (0.0, 0));
    assert_eq!(found, ([-16, 24], 0));
    // A start that already predicts well enough is kept.
    let kept = search_fast(&r, &moved, &spot, (&[[0, 0]], [0, 0]), (0.0, u64::MAX));
    assert_eq!(kept.0, [0, 0]);
    // 5.5 right and 2.25 down: the search lands within half a sample, on a quarter-sample
    // vector, and the refinement's vector predicts no worse through the real filter.
    let current = plane(5.5, 2.25);
    let moved = plane_of(&current, w);
    let (mv, _) = search_fast(&r, &moved, &spot, (&[[0, 0]], [0, 0]), (0.0, 0));
    assert!((mv[0] - 18).abs() <= 4 && (mv[1] - 44).abs() <= 4, "{mv:?}");
    assert!(mv.iter().all(|v| v % 4 == 0), "half samples: {mv:?}");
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
    let refined = refine(&r, &t, (mv, [0, 0]), 0.0);
    let sad = |mv: [i32; 2]| {
        let mut out = vec![0; 256];
        predict(&r, 0, 40, 40, 16, 16, mv, 8, &mut out);
        out.iter()
            .zip(&source)
            .map(|(a, b)| (a - b).abs())
            .sum::<i32>()
    };
    assert!(sad(refined) <= sad(mv));
    assert!(
        refined
            .iter()
            .zip(&mv)
            .all(|(a, b)| (a - b).abs() <= 2 && a % 2 == 0)
    );
}

#[test]
fn the_fast_search_stays_within_the_specification_s_range() {
    let (w, h) = (4096usize, 8usize);
    let luma: Vec<u16> = (0..h)
        .flat_map(|_| (0..w).map(|x| (x / 16) as u16))
        .collect();
    let chroma = vec![128; (w / 2) * (h / 2)];
    let planes = [luma, chroma.clone(), chroma];
    let r = Reference::new(&planes, w, h).unwrap();
    let source = Plane::new(w, h, 255);
    let spot = Spot {
        x: 0,
        y: 0,
        n: 8,
        frame: (w, h),
    };
    let (mv, _) = search_fast(&r, &source, &spot, (&[[0, 16000]], [0, 16000]), (0.0, 0));
    assert!(mv.iter().all(|v| v.abs() < 1 << 14), "{mv:?}");
    let t = Target {
        source: &[255; 64],
        x: 0,
        y: 0,
        n: 8,
        frame: (w, h),
        bit_depth: 8,
    };
    let mv = refine(&r, &t, ([0, (1 << 14) - 8], [0, (1 << 14) - 8]), 0.0);
    assert!(mv.iter().all(|v| v.abs() < 1 << 14), "{mv:?}");
}

#[test]
fn the_scout_finds_a_far_move_to_within_two_samples() {
    use super::{APART_LIMIT, scout};
    let (w, h) = (256usize, 256usize);
    // Slow waves, so that the sum falls all the way to the place the picture moved from.
    let wave = |x: f64, y: f64| {
        128.0 + 50.0 * (x * 0.031).sin() * (y * 0.027).cos() + 40.0 * ((x + 2.0 * y) * 0.019).sin()
    };
    let plane = |dx: f64, dy: f64| -> Vec<u16> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| wave(x as f64 + dx, y as f64 + dy) as u16))
            .collect()
    };
    let chroma = vec![128; (w / 2) * (h / 2)];
    let planes = [plane(0.0, 0.0), chroma.clone(), chroma];
    let r = Reference::new(&planes, w, h).unwrap();
    let spot = Spot {
        x: 96,
        y: 96,
        n: 64,
        frame: (w, h),
    };
    // 22 samples right and 10 up: a vector of -80 rows and 176 columns, in eighths.
    let moved = plane_of(&plane(22.0, -10.0), w);
    let mv = scout(&r, &moved, &spot, 0);
    assert!(
        (mv[0] + 80).abs() <= 16 && (mv[1] - 176).abs() <= 16,
        "{mv:?}"
    );
    assert!(mv.iter().all(|v| v % 16 == 0), "even whole samples: {mv:?}");
    // A picture that didn't move, or one predicted well enough from where it is, stays.
    let still = plane_of(&planes[0], w);
    assert_eq!(scout(&r, &still, &spot, 0), [0, 0]);
    assert_eq!(scout(&r, &moved, &spot, u64::MAX), [0, 0]);
    // No vector goes past what any stack can code a difference from.
    let far = Spot { x: 0, y: 0, ..spot };
    let mv = scout(&r, &moved, &far, 0);
    assert!(mv.iter().all(|v| v.abs() <= APART_LIMIT), "{mv:?}");
}

#[test]
fn the_refinement_keeps_the_prediction_of_the_cheapest_vector() {
    use super::refine_kept;
    use crate::inter::{Room, predict_in};
    use crate::mvcode;
    let (w, h) = (64usize, 64usize);
    let mut room = Room::default();
    for (bit_depth, scale) in [(8u8, 1u16), (10, 4)] {
        let plane = |dx: f64, dy: f64| -> Vec<u16> {
            let at = move |x: usize, y: usize| pattern(x as f64 + dx, y as f64 + dy) * scale;
            (0..h).flat_map(|y| (0..w).map(move |x| at(x, y))).collect()
        };
        let chroma = vec![128; w * h / 4];
        let planes = [plane(0.0, 0.0), chroma.clone(), chroma];
        let r = Reference::new(&planes, w, h).unwrap().within(bit_depth);
        let current = plane(1.6, -0.8);
        // Inside the frame, at its corners and past them, each size in the room the one
        // before left.
        for (x, y, n) in [(24, 24, 16), (0, 0, 8), (56, 56, 8), (0, 32, 32)] {
            let source: Vec<u16> = (y..y + n)
                .flat_map(|y| current[y * w + x..y * w + x + n].to_vec())
                .collect();
            let t = Target {
                source: &source[..],
                x,
                y,
                n,
                frame: (w, h),
                bit_depth,
            };
            for (mv, rate) in [
                ([-4, 12], 0.0),
                ([-8, 12], 3.5),
                ([0, 0], 90.0),
                ([-20, -36], 1.0),
            ] {
                let mut one = |v: [i32; 2]| {
                    let mut out = vec![0u16; n * n];
                    predict_in(&r, (0, x, y), (n, n), v, bit_depth, &mut out, &mut room);
                    out
                };
                let mut best = (mv, f64::MAX, Vec::new());
                for (dr, dc) in [(-2, 0), (0, -2), (0, 0), (0, 2), (2, 0)] {
                    let v = [mv[0] + dr, mv[1] + dc];
                    let out = one(v);
                    let sad: u32 = out
                        .iter()
                        .zip(&source)
                        .map(|(a, b)| u32::from(a.abs_diff(*b)))
                        .sum();
                    let cost = f64::from(sad) + rate * mvcode::estimate_bits(v);
                    if cost < best.1 {
                        best = (v, cost, out);
                    }
                }
                let (found, any) = refine_kept(&r, &t, (mv, [0, 0]), rate, &mut room);
                assert!(any);
                assert_eq!(found, best.0, "{x} {y} {n} {mv:?}");
                assert_eq!(room.kept, best.2, "{x} {y} {n} {mv:?}");
            }
        }
    }
}
