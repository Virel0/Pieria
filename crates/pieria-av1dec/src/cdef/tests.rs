use pieria_core::Limits;

use super::*;

fn block(sample: impl Fn(usize, usize) -> u16) -> Plane {
    let mut plane = Plane::new(8, 8, 0, &Limits::default()).unwrap();
    for y in 0..8 {
        for x in 0..8 {
            plane.set(x, y, sample(x, y));
        }
    }
    plane
}

#[test]
fn the_direction_is_the_one_the_block_is_constant_along() {
    // Rows alike: horizontal, direction 2. Columns alike: vertical, direction 6. The two
    // diagonals: 0 and 4.
    let stripes = |v: usize| if v % 4 < 2 { 60 } else { 200 };
    assert_eq!(direction(&block(|_, y| stripes(y)), 0, 0, 8).0, 2);
    assert_eq!(direction(&block(|x, _| stripes(x)), 0, 0, 8).0, 6);
    assert_eq!(direction(&block(|x, y| stripes(x + y)), 0, 0, 8).0, 0);
    assert_eq!(direction(&block(|x, y| stripes(7 + y - x)), 0, 0, 8).0, 4);
}

#[test]
fn a_flat_block_has_no_direction_and_no_variance() {
    assert_eq!(direction(&block(|_, _| 77), 0, 0, 8), (0, 0));
    // Ten-bit samples are judged by their top eight bits.
    let fine = direction(&block(|x, _| 400 + (x as u16 & 3)), 0, 0, 10);
    assert_eq!(fine, (0, 0));
}

#[test]
fn a_difference_is_kept_whole_below_the_threshold_and_fades_above_it() {
    // No strength, no change.
    assert_eq!(constrain(9, 0, 5), 0);
    // threshold 4, damping 3: the difference is halved before it is taken off the threshold.
    assert_eq!(constrain(1, 4, 3), 1);
    assert_eq!(constrain(5, 4, 3), 2);
    assert_eq!(constrain(-5, 4, 3), -2);
    assert_eq!(constrain(8, 4, 3), 0);
    assert_eq!(constrain(100, 4, 3), 0);
    // A damping below the threshold's size doesn't shift at all.
    assert_eq!(constrain(3, 16, 2), 3);
    assert_eq!(constrain(20, 16, 2), 0);
}
