use super::*;
use crate::consts::block;
use crate::craft::test_frame;

#[test]
fn a_wedge_and_its_other_sign_sum_to_64() {
    let wedges = WedgeMasks::new();
    for size in [block::B8X8, block::B32X32, 7, 8, 18, 19] {
        for wedge in 0..16 {
            let (mut a, mut b) = (
                vec![0u8; MAX_SIDE * MAX_SIDE],
                vec![0u8; MAX_SIDE * MAX_SIDE],
            );
            wedges.fill(size, false, wedge, &mut a);
            wedges.fill(size, true, wedge, &mut b);
            let (w, h) = (block_width(size), block_height(size));
            for i in 0..h {
                for j in 0..w {
                    let at = i * MAX_SIDE + j;
                    assert_eq!(a[at] + b[at], 64, "size {size} wedge {wedge} at {i},{j}");
                }
            }
            // Sign 0 gives the smaller weight to the block's first row and column on average.
            let edge: u32 = (0..w).map(|j| u32::from(a[j])).sum::<u32>()
                + (1..h).map(|i| u32::from(a[i * MAX_SIDE])).sum::<u32>();
            assert!((edge + (w + h - 1) as u32 / 2) / (w + h - 1) as u32 >= 32);
        }
    }
}

#[test]
fn the_vertical_master_mask_rises_across_and_the_horizontal_one_down() {
    let wedges = WedgeMasks::new();
    let at = |dir: usize, i: usize, j: usize| wedges.master[(dir * MASTER + i) * MASTER + j];
    assert_eq!((at(VERTICAL, 5, 0), at(VERTICAL, 5, 63)), (0, 64));
    assert_eq!((at(HORIZONTAL, 0, 9), at(HORIZONTAL, 63, 9)), (0, 64));
    assert_eq!(at(OBLIQUE63, 10, 20) + at(OBLIQUE117, 10, 63 - 20), 64);
    assert_eq!(at(OBLIQUE27, 20, 10), at(OBLIQUE63, 10, 20));
}

#[test]
fn nearer_reference_frames_weigh_more() {
    test_frame(|f| {
        // LAST is 1 frame back and ALTREF 3 ahead: the nearer one takes the larger weight.
        let [fwd, back] = f.distance_weights([1, 7]);
        assert_eq!(fwd + back, 16);
        assert!(fwd > back, "{fwd} {back}");
        // At equal distances the table's first row leans to the second frame.
        assert_eq!(f.distance_weights([1, 5]), [7, 9]);
    });
}
