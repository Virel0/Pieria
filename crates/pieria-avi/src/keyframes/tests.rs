#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

#[test]
fn finds_the_first_slice_past_other_units() {
    let frame = [0, 0, 1, 0x06, 5, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x65, 0x88];
    assert_eq!(first_slice(&frame), Some(IDR_SLICE));
    assert!(starts_idr(&frame));
    assert!(!starts_idr(&[0, 0, 1, 0x41, 0x9A]));
    assert_eq!(first_slice(&[0, 0, 1, 0x09, 0x10]), None);
}
