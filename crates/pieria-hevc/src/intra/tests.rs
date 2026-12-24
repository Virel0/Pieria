//! The intra predictors against the formulas of 8.4.4.2, on neighbouring samples small enough
//! to work out by hand.

use super::*;

/// The samples around a block of `n`, from p[−1][y] and p[x][−1] as functions, and a corner.
fn around(
    n: usize,
    left: impl Fn(usize) -> u16,
    top: impl Fn(usize) -> u16,
    corner: u16,
) -> Around {
    let mut a = Around { line: [0; 129], n };
    for i in 0..2 * n {
        a.line[2 * n - 1 - i] = left(i);
        a.line[2 * n + 1 + i] = top(i);
    }
    a.line[2 * n] = corner;
    a
}

fn predict(a: &Around, mode: u8, edge: bool) -> Vec<u16> {
    let mut out = vec![0; a.n * a.n];
    let to = Target {
        data: &mut out,
        at: 0,
        stride: a.n,
    };
    a.predict(mode, edge, 8, to);
    out
}

#[test]
fn flat_neighbours_predict_a_flat_block_in_every_mode() {
    for n in [4, 8, 16, 32] {
        let a = around(n, |_| 77, |_| 77, 77);
        for mode in 0..=34 {
            assert!(
                predict(&a, mode, true).iter().all(|&s| s == 77),
                "N {n}, mode {mode}"
            );
        }
    }
}

#[test]
fn planar_follows_8_4_4_2_4() {
    let a = around(4, |y| 10 + 4 * y as u16, |x| 100 + 8 * x as u16, 50);
    let out = predict(&a, 0, true);
    for y in 0..4i32 {
        for x in 0..4i32 {
            let (left, top) = (10 + 4 * y, 100 + 8 * x);
            let (right, bottom) = (100 + 8 * 4, 10 + 4 * 4);
            let want =
                ((3 - x) * left + (x + 1) * right + (3 - y) * top + (y + 1) * bottom + 4) >> 3;
            assert_eq!(i32::from(out[(y * 4 + x) as usize]), want, "({x}, {y})");
        }
    }
}

#[test]
fn dc_follows_8_4_4_2_5() {
    let a = around(4, |y| 20 + y as u16, |x| 60 + 2 * x as u16, 0);
    // (20 + 21 + 22 + 23 + 60 + 62 + 64 + 66 + 4) >> 3 = 42
    let plain = predict(&a, 1, false);
    assert!(plain.iter().all(|&s| s == 42));
    let edged = predict(&a, 1, true);
    assert_eq!(edged[0], (20 + 2 * 42 + 60 + 2) >> 2);
    assert_eq!(edged[2], (64 + 3 * 42 + 2) >> 2);
    assert_eq!(edged[3 * 4], (23 + 3 * 42 + 2) >> 2);
    assert_eq!(edged[5], 42);
}

#[test]
fn the_vertical_and_horizontal_modes_copy_a_side() {
    let a = around(4, |y| 30 + 10 * y as u16, |x| 100 + x as u16, 90);
    let vertical = predict(&a, 26, false);
    let horizontal = predict(&a, 10, false);
    for y in 0..4 {
        for x in 0..4 {
            assert_eq!(vertical[y * 4 + x], 100 + x as u16);
            assert_eq!(horizontal[y * 4 + x], 30 + 10 * y as u16);
        }
    }
    // With the edge filter (8-60, 8-68): the first column follows the left side's slope.
    let vertical = predict(&a, 26, true);
    for y in 0..4i32 {
        assert_eq!(
            i32::from(vertical[(y * 4) as usize]),
            100 + ((30 + 10 * y - 90) >> 1)
        );
    }
    let horizontal = predict(&a, 10, true);
    for x in 0..4i32 {
        assert_eq!(
            i32::from(horizontal[x as usize]),
            30 + ((100 + x - 90) >> 1)
        );
    }
    // The filter's result is clipped.
    let steep = around(4, |_| 255, |_| 250, 0);
    assert_eq!(predict(&steep, 26, true)[0], 255);
}

#[test]
fn the_diagonal_modes_read_along_45_degrees() {
    let a = around(4, |y| 10 + y as u16, |x| 100 + x as u16, 50);
    // Mode 34 (angle 32): p[x + y + 1][−1]. Mode 2: p[−1][x + y + 1].
    let down_left = predict(&a, 34, false);
    let up_right = predict(&a, 2, false);
    for y in 0..4 {
        for x in 0..4 {
            assert_eq!(down_left[y * 4 + x], 101 + (x + y) as u16);
            assert_eq!(up_right[y * 4 + x], 11 + (x + y) as u16);
        }
    }
    // Mode 18 (angle −32): the diagonal through the corner.
    let diagonal = predict(&a, 18, false);
    assert_eq!([diagonal[0], diagonal[5], diagonal[10]], [50; 3]);
    assert_eq!([diagonal[1], diagonal[4], diagonal[3 * 4]], [100, 10, 12]);
    // Mode 27 (angle 2): two thirty-seconds of the way to the next sample a line.
    let near = predict(&a, 27, false);
    assert_eq!(i32::from(near[3 * 4 + 1]), (24 * 101 + 8 * 102 + 16) >> 5);
}

#[test]
fn missing_neighbours_are_substituted() {
    // Only p[2][−1] and p[3][−1] there: everything before takes the first, after the last.
    let mut a = around(4, |_| 1, |x| 100 + x as u16, 2);
    let mut available = [false; 129];
    available[9 + 2] = true;
    available[9 + 3] = true;
    a.substitute(&available, 8);
    assert!(a.line[..=9 + 2].iter().all(|&s| s == 102));
    assert!(a.line[9 + 3..17].iter().all(|&s| s == 103));
    // None there: mid-grey, at the bit depth.
    let mut a = around(8, |_| 1, |_| 2, 3);
    a.substitute(&[false; 129], 10);
    assert!(a.line[..33].iter().all(|&s| s == 512));
}

#[test]
fn smoothing_follows_8_4_4_2_3() {
    let mut a = around(8, |y| (y * y) as u16, |x| 3 * x as u16, 40);
    let before = a.clone();
    assert!(!a.smooth(false, 8));
    // The two ends stay; the others are (a + 2b + c + 2) >> 2 of the unfiltered line.
    assert_eq!((a.line[0], a.line[32]), (before.line[0], before.line[32]));
    for i in 1..32 {
        let [x, y, z] = [i - 1, i, i + 1].map(|j| u32::from(before.line[j]));
        assert_eq!(u32::from(a.line[i]), (x + 2 * y + z + 2) >> 2, "{i}");
    }
    // The strong filter: only for sides flat enough, then a ramp between the ends (8-37, 8-39).
    let mut ramp = around(32, |y| 100 + y as u16 / 8, |x| 100 + x as u16 / 8, 100);
    assert!(ramp.smooth(true, 8));
    for i in 0..63i32 {
        let want = ((63 - i) * 100 + (i + 1) * 107 + 32) >> 6;
        assert_eq!(i32::from(ramp.line[(65 + i) as usize]), want);
        assert_eq!(i32::from(ramp.line[(63 - i) as usize]), want);
    }
    let mut bent = around(32, |y| if y < 32 { 100 } else { 125 }, |_| 100, 100);
    assert!(!bent.smooth(true, 8));
    // At 10 bits the threshold is four times as large.
    let mut bent = around(32, |y| if y < 32 { 100 } else { 125 }, |_| 100, 100);
    assert!(bent.smooth(true, 10));
}
