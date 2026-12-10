#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use super::*;

/// The video frames of `tests/files/hevc-mp3.avi`, in decode order: an IDR picture, two
/// pictures, then a CRA picture whose three RASL pictures follow it.
fn frames() -> Vec<Vec<u8>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/hevc-mp3.avi");
    let data = std::fs::read(path).unwrap();
    let limits = Limits::default();
    let avi = crate::read(data.as_slice(), &limits).unwrap();
    let index = crate::read_index(data.as_slice(), &avi, &limits).unwrap();
    let mut out = Vec::new();
    crate::each_chunk(data.as_slice(), &avi, &index, &[0], 0, &limits, |c| {
        out.push(c.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn without_parameter_sets_frames_are_shown_in_decode_order_after_the_largest_window() {
    let mut order = HevcOrder::new(&[], Limits::default());
    assert_eq!(order.window(), MOST_FRAMES);
    let mut out = Vec::new();
    for t in 0..20 {
        out.extend(order.push(t, &[0, 0, 1, 0x02, 0x01, 0xD0]));
    }
    assert_eq!(out.len(), 4);
    out.extend(order.finish());
    assert_eq!(out, (0..20).map(|t| (t, t)).collect::<Vec<_>>());
}

#[test]
fn reads_the_window_from_the_sequence_parameter_set() {
    // ffprobe reports has_b_frames=2 for the stream.
    let frames = frames();
    assert_eq!(HevcOrder::new(&frames[0], Limits::default()).window(), 2);
}

#[test]
fn a_cra_picture_after_an_end_of_sequence_puts_out_every_frame_held() {
    let frames = frames();
    let run = |end_of_sequence: bool| {
        let mut order = HevcOrder::new(&[], Limits::default());
        let mut out = Vec::new();
        for (t, frame) in frames.iter().take(4).enumerate() {
            let mut frame = frame.clone();
            if end_of_sequence && t == 2 {
                frame.extend_from_slice(&END_OF_SEQUENCE);
            }
            out.push(order.push(t as u64, &frame));
        }
        out
    };
    // The CRA picture, decoded fourth, continues the coded video sequence: of the two frames
    // held before it, one goes out to keep two held.
    let continued = run(false);
    assert_eq!(continued[3].len(), 1);
    // After an end of sequence it starts a new one, putting out both.
    let fresh = run(true);
    let mut put_out: Vec<u64> = fresh[3].iter().map(|&(d, _)| d).collect();
    put_out.sort_unstable();
    assert_eq!(put_out, [1, 2]);
}
