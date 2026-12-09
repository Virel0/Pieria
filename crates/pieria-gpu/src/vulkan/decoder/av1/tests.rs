use super::*;

#[test]
fn numbers_levels_as_the_headers_do() {
    assert_eq!(std_level(0), Some(0));
    assert_eq!(std_level(12), Some(12));
    assert_eq!(std_level(23), Some(23));
    assert_eq!(std_level(24), None);
    assert_eq!(std_level(31), Some(0));
}
