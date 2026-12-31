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

#[test]
fn a_reference_within_eight_bits_sums_as_one_of_any_depth() {
    // Samples of 8 bits in both pictures: the reference marked so gives every sum the
    // unmarked one gives, whole and stopped, inside and across the edges.
    let (w, h) = (72, 72);
    let eight = |seed| {
        noise(w, h, seed)
            .iter()
            .map(|s| s >> 2)
            .collect::<Vec<u16>>()
    };
    let planes = [eight(5), noise(36, 36, 6), noise(36, 36, 7)];
    let wide = Reference::new(&planes, w, h).unwrap();
    let narrow = wide.within(8);
    let mut source = Plane::new(128, 128, 0);
    for (y, line) in eight(8).chunks(w).enumerate() {
        source.row_mut(0, y, w).copy_from_slice(line);
    }
    for (x, y, n) in [(0, 0, 8), (8, 0, 64), (24, 8, 16), (32, 16, 32), (3, 5, 16)] {
        for (dx, dy) in [(0, 0), (3, 2), (-3, 0), (0, -5), (5, 9), (-50, -40)] {
            for half in [(false, false), (true, false), (false, true), (true, true)] {
                let whole = wide.sad(&source, (x, y, n), (dx, dy), half);
                assert_eq!(narrow.sad(&source, (x, y, n), (dx, dy), half), whole);
                for stop in [0, whole / 3, whole, whole + 1] {
                    let at = ((dx, dy), half);
                    assert_eq!(
                        narrow.sad_until(&source, (x, y, n), at, stop),
                        wide.sad_until(&source, (x, y, n), at, stop),
                        "{x} {y} {n} {dx} {dy} {half:?} {stop}"
                    );
                }
            }
        }
    }
    // A depth of 10 bits marks nothing: its samples are summed in 16 bits.
    let ten = [noise(w, h, 9), noise(36, 36, 6), noise(36, 36, 7)];
    let r = Reference::new(&ten, w, h).unwrap();
    assert_eq!(
        r.within(10).sad(&source, (8, 8, 16), (1, 1), (true, false)),
        r.sad(&source, (8, 8, 16), (1, 1), (true, false))
    );
}

#[test]
fn sums_from_bytes_are_the_sums_of_the_samples_inside_and_past_the_edges() {
    use crate::coarse::{Bytes, Coarse, bytes_of};
    // A reconstruction of 8 bits extended to whole superblocks, of which 150 × 100 show.
    let (w, h) = (150, 100);
    let mut planes = [(192, 128, 5), (96, 64, 6), (96, 64, 7)].map(|(pw, ph, seed)| {
        let mut plane = Plane::new(pw, ph, 0);
        for (y, line) in noise(pw, ph, seed).chunks(pw).enumerate() {
            for (d, s) in plane.row_mut(0, y, pw).iter_mut().zip(line) {
                *d = s >> 2;
            }
        }
        plane
    });
    let source = std::mem::take(&mut planes[1]);
    planes[1] = planes[2].clone();
    let [luma, ..] = &planes;
    let coarse = Coarse::of(luma, (w, h), 8);
    let plain = Reference::of_planes(&planes, w, h).unwrap().within(8);
    let quick = plain.with_coarse(&coarse);
    // The picture's superblock at 64, 0 in bytes: a window of a plane 96 wide.
    let mut window = Plane::window(64, 0, 64, 64);
    for y in 0..64 {
        let line = source.row(16, y, 64).to_vec();
        window.row_mut(64, y, 64).copy_from_slice(&line);
    }
    let mut copy = Vec::new();
    bytes_of(&window, (64, 0), (64, 64), &mut copy);
    let bytes = Bytes {
        samples: &copy,
        stride: 64,
        x0: 64,
        y0: 0,
    };
    let mut past = 0;
    for (x, y, n) in [
        (64, 0, 64),
        (64, 0, 32),
        (96, 32, 32),
        (112, 48, 16),
        (72, 8, 8),
    ] {
        for (dx, dy) in [
            (0, 0),
            (5, -3),
            (-70, 2),
            (20, 40),
            (60, 60),
            (-144, -80),
            (86, 100),
        ] {
            for half in [(false, false), (true, false), (false, true), (true, true)] {
                let whole = plain.sad(&window, (x, y, n), (dx, dy), half);
                for stop in [u64::MAX, whole / 2, 0] {
                    let at = ((dx, dy), half);
                    let got = quick.sad_bytes(&bytes, (x, y, n), at, stop);
                    let inside = x as i64 + dx >= 0 && y as i64 + dy >= 0;
                    past += usize::from(!inside || x as i64 + dx + n as i64 > w as i64);
                    // Past the edges the samples' own sum has no rows to stop at; a sum
                    // stopped short is one of whole rows either way.
                    if stop == u64::MAX {
                        assert_eq!(got, Some(whole), "{x} {y} {n} {dx} {dy} {half:?}");
                    } else {
                        assert!(got.is_some_and(|sum| sum >= stop.min(whole) && sum <= whole));
                    }
                }
            }
        }
    }
    assert!(past > 100);
    // Outside the picture's own part, further out than the copy reaches, or with no copy.
    let at = ((0, 0), (false, false));
    assert_eq!(quick.sad_bytes(&bytes, (56, 0, 16), at, u64::MAX), None);
    let far = ((-300, 0), (false, false));
    assert_eq!(quick.sad_bytes(&bytes, (64, 0, 16), far, u64::MAX), None);
    assert_eq!(plain.sad_bytes(&bytes, (64, 0, 16), at, u64::MAX), None);
}
