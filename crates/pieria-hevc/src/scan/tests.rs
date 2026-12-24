//! Scan orders against 6.5.3 to 6.5.5.

use super::*;

#[test]
fn the_diagonal_scan_goes_up_and_right() {
    let want = [
        [0, 0],
        [0, 1],
        [1, 0],
        [0, 2],
        [1, 1],
        [2, 0],
        [0, 3],
        [1, 2],
        [2, 1],
        [3, 0],
        [1, 3],
        [2, 2],
        [3, 1],
        [2, 3],
        [3, 2],
        [3, 3],
    ];
    assert_eq!(positions(0), &want);
    assert_eq!(sub_blocks(4, 0), &want);
    assert_eq!(sub_blocks(3, 0), &[[0, 0], [0, 1], [1, 0], [1, 1]]);
    assert_eq!(sub_blocks(2, 0), &[[0, 0]]);
    // Every place of an 8x8 block once, the last in the far corner.
    let d = diagonal_8();
    let mut seen = [false; 64];
    for &[x, y] in d {
        seen[usize::from(y) * 8 + usize::from(x)] = true;
    }
    assert!(seen.iter().all(|&s| s));
    assert_eq!((d[0], d[1], d[2], d[63]), ([0, 0], [0, 1], [1, 0], [7, 7]));
    assert_eq!(sub_blocks(5, 0), &d[..]);
}

#[test]
fn horizontal_and_vertical_scans_go_by_lines_and_columns() {
    let h = positions(1);
    assert_eq!((h[0], h[1], h[4], h[15]), ([0, 0], [1, 0], [0, 1], [3, 3]));
    let v = positions(2);
    assert_eq!((v[0], v[1], v[4], v[15]), ([0, 0], [0, 1], [1, 0], [3, 3]));
    // An 8x8 block's four sub-blocks likewise.
    assert_eq!(sub_blocks(3, 1), &[[0, 0], [1, 0], [0, 1], [1, 1]]);
    assert_eq!(sub_blocks(3, 2), &[[0, 0], [0, 1], [1, 0], [1, 1]]);
}
