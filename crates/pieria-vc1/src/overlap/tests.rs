use super::*;

#[test]
fn the_filter_is_the_standards_matrix() {
    // (7 0 0 1; -1 7 1 1; 1 1 7 -1; 1 0 0 7) with the rounding 4, 3, 4, 3, shifted by 3.
    assert_eq!(filter([8, 16, 24, 32], false), [11, 20, 20, 29]);
    // The other lines round with 3, 4, 3, 4.
    assert_eq!(filter([1, 1, 1, 1], true), [1, 1, 1, 1]);
    assert_eq!(filter([0, 0, 0, 4], false), [1, 0, 0, 3]);
    assert_eq!(filter([0, 0, 0, 4], true), [0, 1, -1, 4]);
    // A flat edge stays flat, below zero as above.
    assert_eq!(filter([-40, -40, -40, -40], false), [-40; 4]);
}

#[test]
fn only_edges_between_intra_blocks_are_smoothed() {
    let mut rows = Rows::default();
    rows.reset(2);
    let mut left = [0i16; 64];
    let right = [80i16; 64];
    left.iter_mut().for_each(|v| *v = -80);
    for blk in 0..4 {
        rows.store(0, blk, &left, false);
        rows.store(1, blk, &right, false);
    }
    let intra = Mb {
        intra: 0x0F,
        overlap: true,
        ..Mb::default()
    };
    let mut frame = Frame::new(2, 1, &pieria_core::Limits::default()).unwrap();
    rows.finish_row(&[intra, intra], None, &mut frame, Lines::FRAME, 0, true);
    rows.flush(&[intra, intra], &mut frame, Lines::FRAME, 0);
    // The two samples each side of the macroblocks' edge moved towards each other.
    // -80 and 80 become -60, -40, 40 and 60 across the edge, then 128 is added.
    assert_eq!(&frame.data[0][13..19], &[48, 68, 88, 168, 188, 208][..]);
    // With one macroblock's flag clear the edge is left alone.
    let plain = Mb {
        overlap: false,
        ..intra
    };
    rows.reset(2);
    for blk in 0..4 {
        rows.store(0, blk, &left, false);
        rows.store(1, blk, &right, false);
    }
    rows.finish_row(&[intra, plain], None, &mut frame, Lines::FRAME, 0, true);
    rows.flush(&[intra, plain], &mut frame, Lines::FRAME, 0);
    assert_eq!(&frame.data[0][14..18], &[48, 48, 208, 208][..]);
}
