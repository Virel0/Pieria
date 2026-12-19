//! The sums and windows of blocks that reach past the reference's edges, or stop early,
//! against each sample read the plain way: clamped into the plane one at a time.

use super::Reference;
use crate::plane::Plane;

/// A plane of `w` × `h` samples of at most 10 bits from `seed`.
fn noise(w: usize, h: usize, seed: u64) -> Vec<u16> {
    let mut x = seed;
    (0..w * h)
        .map(|_| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (x >> 54) as u16
        })
        .collect()
}

#[test]
fn blocks_past_the_edges_sum_and_copy_as_clamped_samples_do() {
    let (w, h) = (40, 24);
    let planes = [noise(w, h, 1), noise(20, 12, 2), noise(20, 12, 3)];
    let r = Reference::new(&planes, w, h).unwrap();
    let mut source = Plane::new(64, 64, 0);
    for (y, line) in noise(64, 64, 4).chunks(64).enumerate() {
        source.row_mut(0, y, 64).copy_from_slice(line);
    }
    let at = |x: i64, y: i64| {
        let (x, y) = (x.clamp(0, w as i64 - 1), y.clamp(0, h as i64 - 1));
        u64::from(planes[0][y as usize * w + x as usize])
    };
    for (x, y, n) in [(0, 0, 16), (24, 8, 16), (32, 16, 8), (8, 0, 32), (0, 16, 8)] {
        // Inside, across each edge and wholly past each.
        for (dx, dy) in [
            (0, 0),
            (3, 2),
            (-3, 0),
            (0, -5),
            (0, 9),
            (30, 3),
            (-50, -40),
            (7, 40),
        ] {
            for half in [(false, false), (true, false), (false, true), (true, true)] {
                let (ex, ey) = (i64::from(half.0), i64::from(half.1));
                let mut sum = 0;
                for i in 0..n {
                    for j in 0..n {
                        let (cx, cy) = (x as i64 + dx + j as i64, y as i64 + dy + i as i64);
                        let mean = (at(cx, cy) + at(cx + ex, cy + ey)).div_ceil(2);
                        sum += u64::from(source.row(x + j, y + i, 1)[0]).abs_diff(mean);
                    }
                }
                assert_eq!(
                    r.sad(&source, (x, y, n), (dx, dy), half),
                    sum,
                    "{x} {y} {n} {dx} {dy}"
                );
                // Stopped, the sum is the whole one under the bound, and the bound or more.
                for stop in [0, sum / 2, sum, sum + 1, u64::MAX] {
                    let got = r.sad_until(&source, (x, y, n), ((dx, dy), half), stop);
                    assert!(if sum < stop {
                        got == sum
                    } else {
                        got >= stop && got <= sum
                    });
                }
            }
            let mut sparse = 0;
            for i in (2..n).step_by(4) {
                for j in (2..n).step_by(4) {
                    let v = at(x as i64 + dx + j as i64, y as i64 + dy + i as i64);
                    sparse += u64::from(source.row(x + j, y + i, 1)[0]).abs_diff(v);
                }
            }
            assert_eq!(r.sad_sparse(&source, (x, y, n), (dx, dy)), sparse);
            let mut window = vec![0; n * n];
            r.window(0, x as i64 + dx, y as i64 + dy, n, n, &mut window);
            for (k, &v) in window.iter().enumerate() {
                let (cx, cy) = (
                    x as i64 + dx + (k % n) as i64,
                    y as i64 + dy + (k / n) as i64,
                );
                assert_eq!(v as u64, at(cx, cy), "window {x} {y} {n} {dx} {dy} at {k}");
            }
        }
    }
}
