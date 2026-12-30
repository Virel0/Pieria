use super::*;
use crate::frame::Frame;
use pieria_core::Limits;

/// A one-macroblock frame whose luma sample at (x, y) is 3x + 5y, and 16 × 16 of it predicted
/// at quarter-sample position `at`.
fn predict(at: (i32, i32), bicubic: bool, rnd: i32, by_field: bool) -> [u8; MAX * MAX] {
    let mut frame = Frame::new(1, 1, &Limits::default()).unwrap();
    for (i, v) in frame.data[0].iter_mut().enumerate() {
        *v = (3 * (i % 16) + 5 * (i / 16)) as u8;
    }
    let r = Reference::new(&frame, 0, (16, 16), Lines::FRAME, by_field);
    let mut out = [0u8; MAX * MAX];
    luma(&r, at, (4, 4), bicubic, rnd, &mut out);
    out
}

#[test]
fn whole_sample_vectors_copy_and_edges_repeat() {
    let out = predict((8, 4), true, 0, false);
    assert_eq!(out[0], 3 * 2 + 5);
    assert_eq!(out[MAX + 1], 3 * 3 + 5 * 2);
    // Left of the picture and above it, the edge samples repeat.
    let out = predict((-8, -8), true, 0, false);
    assert_eq!(&out[..4], &[0, 0, 0, 3]);
    assert_eq!(out[2 * MAX + 3], 3);
    // A frame coded interlaced repeats its first two lines in turn (clause 8.3.2).
    let out = predict((0, -12), true, 0, true);
    assert_eq!([out[0], out[MAX], out[2 * MAX], out[3 * MAX]], [5, 0, 5, 0]);
}

#[test]
fn bicubic_filters_round_as_the_rounding_control_says() {
    // Half a sample to the right on a ramp of 3 a sample: (-1, 9, 9, -1) gives 16 × 7.5.
    let half = |rnd| predict((4 * 2 + 2, 4), true, rnd, false)[0];
    assert_eq!(half(0), (16 * 3 * 2 + 16 * 5 + 24 + 8) as u8 / 16);
    assert_eq!(half(1), (16 * 3 * 2 + 16 * 5 + 24 + 7) as u8 / 16);
    // A quarter down on a ramp of 5 a line: (-4, 53, 18, -3) / 64, rounded with 31 + RND.
    let quarter = |rnd| i32::from(predict((8, 4 * 2 + 1), true, rnd, false)[0]);
    let exact = 64 * (6 + 10) + 5 * (18 - 2 * 3 + 4);
    assert_eq!(quarter(0), (exact + 31) >> 6);
    assert_eq!(quarter(1), (exact + 32) >> 6);
}

#[test]
fn bilinear_weighs_the_four_samples_around() {
    // A quarter right and three quarters down of (2, 1).
    let out = predict((4 * 2 + 1, 4 + 3), false, 0, false);
    let (a, b, c, d) = (11, 14, 16, 19);
    assert_eq!(i32::from(out[0]), (3 * a + b + 9 * c + 3 * d + 8) >> 4);
}

#[test]
fn averaging_rounds_up() {
    let mut a = [0u8; MAX * MAX];
    let mut b = [0u8; MAX * MAX];
    (a[0], b[0], a[1], b[1]) = (10, 13, 255, 255);
    average(&mut a, &b);
    assert_eq!(&a[..2], &[12, 255]);
}
