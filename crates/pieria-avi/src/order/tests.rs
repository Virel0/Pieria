#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

#[test]
fn without_parameter_sets_frames_are_shown_in_decode_order_after_the_largest_window() {
    let mut order = H264Order::new(&[], Limits::default());
    assert_eq!(order.window(), MOST_FRAMES);
    let mut out = Vec::new();
    for t in 0..20 {
        out.extend(order.push(t, &[0, 0, 1, 0x41, 0x9A]));
    }
    assert_eq!(out.len(), 4);
    out.extend(order.finish());
    assert_eq!(out, (0..20).map(|t| (t, t)).collect::<Vec<_>>());
}

#[test]
fn reads_a_streams_window_from_its_sequence_parameter_set() {
    // x264's sequence parameter set for 64x48 High at level 1.0, holding back two frames.
    let sps = [
        0, 0, 0, 1, 0x67, 0x64, 0x00, 0x0A, 0xAC, 0xD9, 0x44, 0x7B, 0x01, 0x10, 0x00, 0x00, 0x03,
        0x00, 0x10, 0x00, 0x00, 0x03, 0x03, 0x20, 0xF1, 0x22, 0x59, 0x60,
    ];
    assert_eq!(H264Order::new(&sps, Limits::default()).window(), 2);
}
