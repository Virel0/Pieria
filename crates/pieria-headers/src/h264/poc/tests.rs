use super::*;
use crate::h264::build::{poc_type_0, poc_type_1, sps, sps_fields};
use crate::h264::slice::{Mmco, RefPicMarking, blank};

/// A frame's first slice: an IDR one, or one of a reference picture (`nal_ref_idc` 2) or not.
fn frame(idr: bool, reference: bool, frame_num: u32) -> SliceHeader {
    let mut s = blank(
        if reference || idr { 2 } else { 0 },
        idr,
        0,
        if idr { 7 } else { 5 },
        0,
    );
    s.frame_num = frame_num;
    s
}

fn field(reference: bool, frame_num: u32, bottom: bool) -> SliceHeader {
    let mut s = frame(false, reference, frame_num);
    (s.field_pic, s.bottom_field) = (true, bottom);
    s
}

fn lsb(mut s: SliceHeader, lsb: u32, bottom_delta: i32) -> SliceHeader {
    (s.pic_order_cnt_lsb, s.delta_pic_order_cnt_bottom) = (lsb, bottom_delta);
    s
}

fn resetting(mut s: SliceHeader) -> SliceHeader {
    s.dec_ref_pic_marking = Some(RefPicMarking::Adaptive(vec![Mmco::UnmarkAll]));
    s
}

fn counts(top: Option<i32>, bottom: Option<i32>) -> PicOrderCnt {
    PicOrderCnt { top, bottom }
}

fn both(top: i32, bottom: i32) -> PicOrderCnt {
    counts(Some(top), Some(bottom))
}

#[test]
fn type_0_carries_the_high_bits_across_wraps_both_ways() {
    let s = sps(&sps_fields(77, &[], 0, &poc_type_0(0), Some(false))); // 16 LSB values
    let mut state = PicOrderCntState::new();
    let mut next = |slice| state.next(&s, &slice).unwrap();
    assert_eq!(next(lsb(frame(true, true, 0), 0, 0)), both(0, 0));
    assert_eq!(next(lsb(frame(false, true, 1), 6, 0)), both(6, 6));
    assert_eq!(next(lsb(frame(false, true, 2), 12, -1)), both(12, 11));
    assert_eq!(
        next(lsb(frame(false, true, 3), 2, 0)),
        both(18, 18),
        "wrapped forward"
    );
    // Back past half the range from the last reference: the high bits step down.
    assert_eq!(next(lsb(frame(false, false, 4), 14, 0)), both(14, 14));
    // A non-reference picture doesn't move the state.
    assert_eq!(next(lsb(frame(false, true, 4), 4, 0)), both(20, 20));
    assert_eq!(
        next(lsb(field(true, 5, false), 8, 0)),
        counts(Some(24), None)
    );
    assert_eq!(
        next(lsb(field(true, 5, true), 9, 0)),
        counts(None, Some(25))
    );
    // A new IDR picture starts again.
    assert_eq!(next(lsb(frame(true, true, 0), 2, 0)).picture(), 2);
}

#[test]
fn type_0_starts_again_after_memory_management_operation_5() {
    let s = sps(&sps_fields(77, &[], 0, &poc_type_0(0), Some(false)));
    let mut state = PicOrderCntState::new();
    let mut next = |slice| state.next(&s, &slice).unwrap();
    next(lsb(frame(true, true, 0), 0, 0));
    next(lsb(frame(false, true, 1), 6, 0));
    // A frame whose bottom field comes first: after the reset its top count is 2.
    let reset = next(resetting(lsb(frame(false, true, 2), 12, -2)));
    assert_eq!((reset, reset.after_reset()), (both(12, 10), both(2, 0)));
    // So the LSBs 1 that follow are 1 above the high bits 0, not past a wrap from 12.
    assert_eq!(next(lsb(frame(false, true, 1), 1, 0)), both(1, 1));
    // After a bottom field's reset, the next count starts from 0 and 0.
    next(resetting(lsb(field(true, 2, true), 9, 0)));
    assert_eq!(next(lsb(frame(false, true, 1), 15, 0)), both(-1, -1));
}

#[test]
fn type_1_follows_the_cycle_of_expected_offsets() {
    // Offsets 3 and 5 a cycle, -2 for non-reference pictures, 1 from top to bottom field.
    let cycle = poc_type_1(false, -2, 1, &[3, 5]);
    let s = sps(&sps_fields(77, &[], 0, &cycle, Some(false)));
    let mut state = PicOrderCntState::new();
    let mut next = |slice| state.next(&s, &slice).unwrap();
    assert_eq!(next(frame(true, true, 0)), both(0, 1));
    assert_eq!(next(frame(false, true, 1)), both(3, 4));
    assert_eq!(
        next(frame(false, false, 2)),
        both(1, 2),
        "expected 3, less 2"
    );
    assert_eq!(next(frame(false, true, 2)), both(8, 9));
    assert_eq!(
        next(frame(false, true, 3)),
        both(11, 12),
        "a cycle of 8, then 3"
    );
    let mut sent = frame(false, true, 4);
    sent.delta_pic_order_cnt = [2, -1];
    assert_eq!(next(sent), both(18, 18));
    assert_eq!(next(field(true, 5, false)), counts(Some(19), None));
    assert_eq!(next(field(true, 5, true)), counts(None, Some(20)));
    // Frame 15: seven cycles of 8, then 3. Frame numbers then wrap at 16, so frame 0 is the
    // 16th: seven cycles, then 3 and 5.
    assert_eq!(next(frame(false, true, 15)), both(59, 60));
    assert_eq!(next(frame(false, true, 0)), both(64, 65));
}

#[test]
fn type_1_with_an_empty_cycle_counts_only_the_offsets() {
    let s = sps(&sps_fields(
        77,
        &[],
        0,
        &poc_type_1(false, -2, 1, &[]),
        None,
    ));
    let mut state = PicOrderCntState::new();
    state.next(&s, &frame(true, true, 0)).unwrap();
    assert_eq!(state.next(&s, &frame(false, true, 3)), Ok(both(0, 1)));
    assert_eq!(state.next(&s, &frame(false, false, 4)), Ok(both(-2, -1)));
}

#[test]
fn type_2_doubles_the_frame_numbers_across_wraps_and_resets() {
    let s = sps(&sps_fields(
        66,
        &[],
        0,
        &[crate::test_bits::ue(2)],
        Some(false),
    ));
    let mut state = PicOrderCntState::new();
    let mut next = |slice| state.next(&s, &slice).unwrap();
    assert_eq!(next(frame(true, true, 0)), both(0, 0));
    assert_eq!(next(frame(false, true, 1)), both(2, 2));
    assert_eq!(next(frame(false, false, 2)), both(3, 3));
    assert_eq!(next(frame(false, true, 2)), both(4, 4));
    assert_eq!(next(frame(false, true, 15)), both(30, 30));
    assert_eq!(next(frame(false, true, 0)), both(32, 32), "wrapped");
    assert_eq!(next(field(false, 1, true)), counts(None, Some(33)));
    assert_eq!(next(resetting(frame(false, true, 3))), both(38, 38));
    assert_eq!(
        next(frame(false, true, 1)),
        both(2, 2),
        "counted from 0 again"
    );
}

#[test]
fn refuses_counts_past_32_bits_and_keeps_its_state() {
    let s = sps(&sps_fields(
        77,
        &[],
        0,
        &poc_type_1(false, 0, 0, &[i64::from(i32::MAX)]),
        None,
    ));
    let mut state = PicOrderCntState::new();
    state.next(&s, &frame(true, true, 0)).unwrap();
    assert_eq!(
        state.next(&s, &frame(false, true, 1)),
        Ok(both(i32::MAX, i32::MAX))
    );
    let before = state;
    assert!(state.next(&s, &frame(false, true, 2)).is_err());
    assert_eq!(state, before);
}
