//! What frames carry to later ones, pinned frame by frame with frames made from the committed
//! `odd` stream (a key frame, then inter frames naming no compound references) by
//! [`super::craft`].

use super::super::*;
use super::craft::{Coding, frame};
use super::stream_frames;

/// The `odd` stream's frames and their headers as read in order.
fn base() -> (Vec<Vec<u8>>, Vec<FrameHeader>) {
    let frames = stream_frames("odd");
    let mut s = Stream::new();
    let headers = frames
        .iter()
        .map(|f| match s.frame(f).unwrap() {
            Some(Frame::Decode { header, .. }) => *header,
            _ => panic!(),
        })
        .collect();
    (frames, headers)
}

/// Reads `frames` in order, giving each one's result.
fn read(frames: &[Vec<u8>]) -> (Stream, Vec<Result<Option<Frame>, pieria_core::Error>>) {
    let mut s = Stream::new();
    let results = frames.iter().map(|f| s.frame(f)).collect();
    (s, results)
}

fn header(r: &Result<Option<Frame>, pieria_core::Error>) -> &FrameHeader {
    match r {
        Ok(Some(Frame::Decode { header, .. })) => header,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_rewritten_frame_reads_as_it_did() {
    let (f, h) = base();
    let same = frame(&h[0], Coding::default(), &f[0]);
    let (_, r) = read(&[same]);
    let mut want = h[0].clone();
    want.uncompressed_size = header(&r[0]).uncompressed_size;
    want.loop_filter.delta_update = header(&r[0]).loop_filter.delta_update;
    assert_eq!(*header(&r[0]), want);
}

#[test]
fn refreshes_the_reference_slots_its_flags_name_from_bit_0() {
    let (f, h) = base();
    let mut one = h[1].clone();
    one.refresh_frame_flags = 0b0000_0001;
    let (s, r) = read(&[f[0].clone(), frame(&one, Coding::default(), &f[1])]);
    let Ok(Some(Frame::Decode { decode, .. })) = &r[1] else {
        panic!()
    };
    let key = 0; // the key frame went in slot 0 and filled every reference slot
    assert_ne!(decode.slot, key);
    let mut next = s.clone();
    let Some(Frame::Decode { decode: after, .. }) = next.frame(&f[2]).unwrap() else {
        panic!()
    };
    assert_eq!(after.pictures[0], Some(decode.slot));
    assert!(after.pictures[1..].iter().all(|p| *p == Some(key)));
}

#[test]
fn carries_loop_filter_deltas_frames_dont_code() {
    let (f, h) = base();
    let mut coded = h[1].clone();
    coded.loop_filter.delta_enabled = true;
    coded.loop_filter.ref_deltas[2] = -5;
    coded.loop_filter.mode_deltas[1] = 3;
    let coding = Coding {
        ref_deltas: [false, false, true, false],
        mode_deltas: [false, true],
        ..Coding::default()
    };
    let mut later = h[2].clone();
    later.loop_filter.delta_enabled = true;
    let frames = [
        f[0].clone(),
        frame(&coded, coding, &f[1]),
        frame(&later, Coding::default(), &f[2]),
    ];
    let (_, r) = read(&frames);
    let lf = header(&r[2]).loop_filter;
    assert_eq!((lf.ref_deltas, lf.mode_deltas), ([1, 0, -5, -1], [0, 3]));
    assert!(!lf.delta_update);
}

#[test]
fn past_independence_resets_segment_features_and_frame_context() {
    let (f, h) = base();
    let mut features = h[1].clone();
    let seg = &mut features.segmentation;
    seg.enabled = true;
    seg.update_data = true;
    seg.feature_enabled[1][SEG_LVL_ALT_Q] = true;
    seg.feature_data[1][SEG_LVL_ALT_Q] = 20;
    let mut kept = h[2].clone();
    kept.segmentation.enabled = true;
    kept.coded_frame_context_idx = 1;
    let mut resilient = kept.clone();
    resilient.error_resilient_mode = true;
    let frames = [
        f[0].clone(),
        frame(&features, Coding::default(), &f[1]),
        frame(&kept, Coding::default(), &f[2]),
        frame(&resilient, Coding::default(), &f[3]),
    ];
    let (_, r) = read(&frames);
    // Carried by an ordinary inter frame, with its own frame context.
    assert_eq!(
        header(&r[2]).segmentation.feature_data[1][SEG_LVL_ALT_Q],
        20
    );
    assert_eq!(header(&r[2]).frame_context_idx, 1);
    // Reset by an error resilient one, which decodes with context 0.
    let h3 = header(&r[3]);
    assert_eq!(
        h3.segmentation.feature_data,
        [[0; SEG_LVL_MAX]; MAX_SEGMENTS]
    );
    assert!(!h3.segmentation.feature_enabled[1][SEG_LVL_ALT_Q]);
    assert_eq!((h3.frame_context_idx, h3.coded_frame_context_idx), (0, 1));
}

/// A key frame in BT.709 full range, then a hidden intra-only frame (profile 0, so BT.601)
/// stored in reference slot 1 alone, then an inter frame naming slot 1 thrice.
fn intra_only_then_inter() -> (Vec<Vec<u8>>, FrameHeader) {
    let (f, h) = base();
    let mut key = h[0].clone();
    key.color.color_space = 2;
    key.color.color_range = true;
    let mut intra = h[0].clone();
    intra.key_frame = false;
    intra.show_frame = false;
    intra.intra_only = true;
    intra.refresh_frame_flags = 0b10;
    intra.coded_frame_context_idx = 2;
    intra.reset_frame_context = 2;
    let mut inter = h[1].clone();
    inter.ref_frame_idx = [1, 1, 1];
    let frames = vec![
        frame(&key, Coding::default(), &f[0]),
        frame(&intra, Coding::default(), &f[0]),
        frame(&inter, Coding::default(), &f[1]),
    ];
    (frames, inter)
}

#[test]
fn an_intra_only_frame_sets_the_colour_inter_frames_after_it_use() {
    let (frames, _) = intra_only_then_inter();
    let (_, r) = read(&frames);
    let intra = header(&r[1]);
    // BT.601 at 8 bits, its range left as the key frame's (6.2).
    assert_eq!(
        (intra.color.color_space, intra.color.color_range),
        (1, true)
    );
    assert_eq!(
        (intra.frame_context_idx, intra.coded_frame_context_idx),
        (0, 2)
    );
    let inter = header(&r[2]);
    assert_eq!(
        (inter.color.color_space, inter.color.color_range),
        (1, true)
    );
}

#[test]
fn shows_a_hidden_intra_only_frame_from_its_slot() {
    let (frames, _) = intra_only_then_inter();
    let mut s = Stream::new();
    s.frame(&frames[0]).unwrap();
    let Some(Frame::Decode { decode, header }) = s.frame(&frames[1]).unwrap() else {
        panic!()
    };
    assert!(!header.show_frame);
    let Some(Frame::Show { slot, stored }) = s.frame(&[0x88 | 1]).unwrap() else {
        panic!()
    };
    assert_eq!((slot, stored.color_space), (decode.slot, 1));
    let Some(Frame::Show { slot: key, .. }) = s.frame(&[0x88]).unwrap() else {
        panic!()
    };
    assert_ne!(key, slot);
}

#[test]
fn refuses_references_of_another_colour_space_or_profile() {
    let (mut frames, mut inter) = intra_only_then_inter();
    // Slot 0 holds the BT.709 key frame, while the frame is in the intra-only frame's BT.601.
    inter.ref_frame_idx = [1, 0, 1];
    let (f, _) = base();
    frames[2] = frame(&inter, Coding::default(), &f[1]);
    assert!(read(&frames).1[2].is_err());
    // Profile 2's bits on an inter frame after profile 0 frames.
    let (f, h) = base();
    let mut two = h[1].clone();
    two.profile = 2;
    assert!(read(&[f[0].clone(), frame(&two, Coding::default(), &f[1])]).1[1].is_err());
}

#[test]
fn takes_scaled_references_within_the_limits() {
    let (f, h) = base();
    let mut half = h[1].clone();
    half.size = [17, 9];
    let (_, r) = read(&[f[0].clone(), frame(&half, Coding::default(), &f[1])]);
    assert_eq!(header(&r[1]).size, [17, 9]);
    // Under half the references' size in each direction: no reference may be scaled to it.
    let mut small = h[1].clone();
    small.size = [16, 8];
    assert!(read(&[f[0].clone(), frame(&small, Coding::default(), &f[1])]).1[1].is_err());
    // The size of a reference, taken from it.
    let frames = [
        f[0].clone(),
        frame(&half, Coding::default(), &f[1]),
        frame(
            &{
                let mut x = h[2].clone();
                x.ref_frame_idx = [0, 0, 0];
                x
            },
            Coding {
                found_ref: Some(0),
                ..Coding::default()
            },
            &f[2],
        ),
    ];
    let (_, r) = read(&frames);
    assert!(r[2].is_ok());
}

#[test]
fn nothing_after_a_lost_frame_is_decoded_until_a_key_frame() {
    let (f, h) = base();
    // F refreshes slot 0 alone and is damaged: its compressed header's marker bit set.
    let mut lost = h[1].clone();
    lost.refresh_frame_flags = 0b01;
    let mut damaged = frame(&lost, Coding::default(), &f[1]);
    let mut s = Stream::new();
    s.frame(&f[0]).unwrap();
    let at = header(&s.frame(&damaged)).uncompressed_size as usize;
    damaged[at] = 0xFF;
    // G names slot 0 and refreshes slot 1; H names slot 1, where G would be; I names only slot
    // 3, which still holds the key frame but may be decoded with what F changed.
    let named = |i: usize, refs: [u8; 3], refresh: u8| {
        let mut x = h[i].clone();
        x.ref_frame_idx = refs;
        x.refresh_frame_flags = refresh;
        frame(&x, Coding::default(), &f[i])
    };
    let g = named(2, [0, 0, 0], 0b10);
    let hh = named(3, [1, 1, 1], 0);
    let i = named(3, [3, 3, 3], 0);
    let (s, r) = read(&[f[0].clone(), damaged, g, hh, i.clone(), f[0].clone(), i]);
    assert!(r[1].is_err() && r[2].is_err() && r[3].is_err() && r[4].is_err());
    assert_eq!(s.lost_references(), 3);
    // The next key frame starts over.
    assert!(matches!(r[5], Ok(Some(_))) && matches!(r[6], Ok(Some(_))));
}
