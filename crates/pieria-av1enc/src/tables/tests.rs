use super::{INTER_INV_SET1, INTER_INV_SET2, in_inter_set};

#[test]
fn the_second_inter_set_holds_the_types_numbered_below_12() {
    let mut set2: Vec<u8> = INTER_INV_SET2.to_vec();
    set2.sort_unstable();
    assert_eq!(set2, (0..12).collect::<Vec<u8>>());
    let mut set1: Vec<u8> = INTER_INV_SET1.to_vec();
    set1.sort_unstable();
    assert_eq!(set1, (0..16).collect::<Vec<u8>>());
    assert!((0..16).all(|t| in_inter_set(2, t) == (t < 12)));
}
