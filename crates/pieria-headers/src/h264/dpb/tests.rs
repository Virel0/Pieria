use super::*;
use crate::h264::build::{poc_type_0, sps, sps_fields};
use crate::h264::slice::{ListModification, blank};
use crate::h264::usability::{BitstreamRestriction, Vui};

/// A sequence with `refs` reference frames, a buffer of `frames` (as the VUI's
/// `max_dec_frame_buffering`), 16 frame numbers, order counts as 8-bit LSBs, and frames only or
/// fields too.
pub(super) fn sequence(refs: u8, frames: u32, fields: bool) -> Sps {
    let mut s = sps(&sps_fields(
        77,
        &[],
        0,
        &poc_type_0(4),
        fields.then_some(false),
    ));
    s.max_num_ref_frames = refs;
    s.vui = Some(Vui {
        restriction: Some(restriction(frames)),
        ..Vui::default()
    });
    s
}

fn restriction(frames: u32) -> BitstreamRestriction {
    BitstreamRestriction {
        motion_vectors_over_pic_boundaries: true,
        max_bytes_per_pic_denom: 0,
        max_bits_per_mb_denom: 0,
        log2_max_mv_length_horizontal: 16,
        log2_max_mv_length_vertical: 16,
        max_num_reorder_frames: frames,
        max_dec_frame_buffering: frames,
    }
}

/// A frame's first slice: `kind` is 'D' for an IDR picture, else 'I', 'P' or 'B'; a reference
/// one (with the sliding window) or not; `order` is its order count LSBs.
pub(super) fn frame(kind: char, frame_num: u32, order: u32, reference: bool) -> SliceHeader {
    let idr = kind == 'D';
    let slice_type = match kind {
        'P' => 0,
        'B' => 1,
        _ => 2,
    };
    let mut s = blank(if reference || idr { 2 } else { 0 }, idr, 0, slice_type, 0);
    s.frame_num = frame_num;
    s.pic_order_cnt_lsb = order;
    s.dec_ref_pic_marking = match (idr, reference) {
        (true, _) => Some(RefPicMarking::Idr {
            no_output_of_prior_pics: false,
            long_term_reference: false,
        }),
        (false, true) => Some(RefPicMarking::SlidingWindow),
        (false, false) => None,
    };
    s
}

/// A field's first slice, as [`frame`]'s.
pub(super) fn field(
    kind: char,
    frame_num: u32,
    order: u32,
    reference: bool,
    bottom: bool,
) -> SliceHeader {
    let mut s = frame(kind, frame_num, order, reference);
    (s.field_pic, s.bottom_field) = (true, bottom);
    s
}

/// `s` with memory management operations.
pub(super) fn with_ops(mut s: SliceHeader, ops: &[Mmco]) -> SliceHeader {
    s.dec_ref_pic_marking = Some(RefPicMarking::Adaptive(ops.to_vec()));
    s
}

/// A buffer driven a picture at a time, keeping `PicOrderCnt()` of each picture put out.
pub(super) struct Run {
    pub(super) dpb: Dpb,
    pub(super) sps: Sps,
    pub(super) out: Vec<i32>,
}

impl Run {
    pub(super) fn new(sps: Sps) -> Self {
        Self {
            dpb: Dpb::new(),
            sps,
            out: Vec::new(),
        }
    }

    pub(super) fn begin(&mut self, slice: &SliceHeader) -> Picture {
        let picture = self.dpb.begin_picture(&self.sps, slice).unwrap();
        self.collect(&picture.output);
        picture
    }

    pub(super) fn end(&mut self) {
        let output = self.dpb.end_picture().unwrap();
        self.collect(&output);
    }

    /// Begins and ends a picture, giving what beginning it gave.
    pub(super) fn picture(&mut self, slice: &SliceHeader) -> Picture {
        let picture = self.begin(slice);
        self.end();
        picture
    }

    pub(super) fn flush(&mut self) {
        let output = self.dpb.flush();
        self.collect(&output);
    }

    fn collect(&mut self, output: &[Output]) {
        self.out.extend(output.iter().map(|o| o.order.picture()));
    }

    /// The stored references: frame number, and each field's marking.
    pub(super) fn marked(&self) -> Vec<(u32, Option<Marking>, Option<Marking>)> {
        let mut marked: Vec<_> = self
            .dpb
            .references()
            .iter()
            .map(|r| (r.frame_num, r.top, r.bottom))
            .collect();
        marked.sort_by_key(|m| m.0);
        marked
    }
}

pub(super) const SHORT: Option<Marking> = Some(Marking::ShortTerm);

#[test]
fn the_buffer_holds_what_the_vui_or_the_level_says() {
    let mut s = sequence(2, 3, false);
    assert_eq!((dpb_frames(&s), slot_count(&s)), (3, 4));
    s.vui = Some(Vui {
        restriction: Some(restriction(1)),
        ..Vui::default()
    });
    s.max_num_ref_frames = 4;
    assert_eq!(dpb_frames(&s), 4, "never fewer than the reference frames");
    s.vui = Some(Vui {
        restriction: Some(restriction(40)),
        ..Vui::default()
    });
    assert_eq!(dpb_frames(&s), 16, "never more than 16");
    // Without a bitstream restriction, MaxDpbFrames: 1920x1088 is 8160 macroblocks.
    (s.vui, s.max_num_ref_frames) = (None, 1);
    (s.pic_width_in_mbs_minus1, s.pic_height_in_map_units_minus1) = (119, 67);
    let at = |s: &Sps, level, profile, flags| {
        let mut s = s.clone();
        (s.level_idc, s.profile_idc, s.constraint_flags) = (level, profile, flags);
        dpb_frames(&s)
    };
    assert_eq!(at(&s, 40, 100, 0), 4, "32768 / 8160");
    assert_eq!(at(&s, 31, 100, 0), 2, "18000 / 8160");
    assert_eq!(at(&s, 51, 100, 0), 16, "184320 / 8160, capped");
    assert_eq!(
        at(&s, 30, 100, 0),
        1,
        "8100 / 8160 is 0: the one reference frame"
    );
    assert_eq!(at(&s, 99, 100, 0), 16, "a level the table doesn't have");
    assert_eq!(at(&s, 40, 100, 0x10), 1, "High intra: inferred 0");
    // Level 1b is 11 with constraint_set3_flag in the Baseline, Main and Extended profiles.
    (s.pic_width_in_mbs_minus1, s.pic_height_in_map_units_minus1) = (10, 8); // 99 macroblocks
    assert_eq!(at(&s, 11, 66, 0x10), 4, "level 1b: 396 / 99");
    assert_eq!(at(&s, 11, 77, 0), 9, "level 1.1: 900 / 99");
    assert_eq!(at(&s, 9, 100, 0), 4, "level 1b as High profiles code it");
}

#[test]
fn pictures_go_out_in_order_as_the_buffer_fills() {
    let mut run = Run::new(sequence(1, 2, false));
    run.picture(&frame('D', 0, 0, true));
    run.picture(&frame('P', 1, 6, true));
    assert!(run.out.is_empty(), "two frames fit");
    run.picture(&frame('B', 2, 2, false));
    assert_eq!(run.out, [0], "the IDR picture bumped out to make room");
    run.picture(&frame('B', 2, 4, false));
    assert_eq!(run.out, [0, 2]);
    run.picture(&frame('P', 2, 12, true));
    assert_eq!(run.out, [0, 2, 4]);
    run.flush();
    assert_eq!(run.out, [0, 2, 4, 6, 12]);
}

#[test]
fn a_non_reference_picture_before_all_waiting_goes_out_at_once() {
    let mut run = Run::new(sequence(1, 1, false));
    run.picture(&frame('D', 0, 0, true));
    let p = run.picture(&frame('P', 1, 8, true));
    assert_eq!(run.out, [0]);
    let b = run.picture(&frame('B', 2, 4, false));
    assert_eq!(run.out, [0, 4], "put out without being stored");
    assert_ne!(b.slot, p.slot);
    // Its slot is free again: the next picture may have it.
    let next = run.picture(&frame('B', 2, 6, false));
    assert_eq!((next.slot, run.out.as_slice()), (b.slot, &[0, 4, 6][..]));
    run.flush();
    assert_eq!(run.out, [0, 4, 6, 8]);
}

#[test]
fn an_idr_picture_puts_out_or_drops_what_came_before() {
    let mut run = Run::new(sequence(2, 4, false));
    run.picture(&frame('D', 0, 0, true));
    run.picture(&frame('P', 1, 8, true));
    run.picture(&frame('B', 2, 4, false));
    run.picture(&frame('D', 0, 0, true));
    assert_eq!(run.out, [0, 4, 8], "bumped out before it is stored");
    assert_eq!(run.marked(), [(0, SHORT, SHORT)]);
    run.picture(&frame('P', 1, 8, true));
    // `no_output_of_prior_pics_flag` drops them.
    let mut quiet = frame('D', 0, 2, true);
    quiet.dec_ref_pic_marking = Some(RefPicMarking::Idr {
        no_output_of_prior_pics: true,
        long_term_reference: false,
    });
    run.picture(&quiet);
    run.flush();
    assert_eq!(run.out, [0, 4, 8, 2]);
    // A change of the buffer's size at an IDR picture empties it too, but puts out what is
    // waiting first, as a joined stream's frames must all be seen.
    let mut run = Run::new(sequence(2, 4, false));
    run.picture(&frame('D', 0, 0, true));
    run.picture(&frame('P', 1, 8, true));
    run.picture(&frame('B', 2, 4, false));
    run.sps = sequence(2, 3, false);
    run.picture(&frame('D', 0, 2, true));
    assert_eq!(
        run.out,
        [0, 4, 8],
        "put out before the new sequence's picture"
    );
    run.flush();
    assert_eq!(run.out, [0, 4, 8, 2]);
}

#[test]
fn operation_5_puts_out_everything_and_starts_counting_again() {
    let mut run = Run::new(sequence(2, 4, false));
    run.picture(&frame('D', 0, 0, true));
    run.picture(&frame('P', 1, 8, true));
    run.picture(&frame('B', 2, 4, false));
    let reset = run.picture(&with_ops(frame('P', 2, 12, true), &[Mmco::UnmarkAll]));
    assert_eq!(reset.order.picture(), 12);
    assert_eq!(run.out, [0, 4, 8]);
    // Kept as frame 0 with order count 0, so the next frame number follows without a gap.
    assert_eq!(run.marked(), [(0, SHORT, SHORT)]);
    let next = run.picture(&frame('P', 1, 4, true));
    assert_eq!(next.order.picture(), 4);
    assert!(next.references.iter().all(|r| !r.non_existing));
    run.flush();
    assert_eq!(run.out, [0, 4, 8, 0, 4]);
}

#[test]
fn slots_stay_with_their_pictures_and_are_handed_on() {
    let s = sequence(2, 2, true);
    let slots = slot_count(&s);
    let mut run = Run::new(s);
    let idr = run.picture(&frame('D', 0, 0, true));
    let top = run.picture(&field('P', 1, 4, true, false));
    let bottom = run.begin(&field('P', 1, 5, true, true));
    assert!(bottom.second_field && !top.second_field);
    assert_eq!(
        bottom.slot, top.slot,
        "a second field shares its first's slot"
    );
    let first = bottom
        .references
        .iter()
        .find(|r| r.slot == top.slot)
        .unwrap();
    assert_eq!((first.top, first.bottom), (SHORT, None));
    run.end();
    let refs = run.picture(&frame('P', 2, 8, true)).references;
    assert_eq!(
        refs.iter().map(|r| r.slot).collect::<Vec<_>>(),
        [idr.slot, top.slot]
    );
    // The IDR frame has left the references (two frames) and gone out: its slot comes back.
    assert_eq!(run.out, [0]);
    let later = run.picture(&frame('P', 3, 12, true));
    assert_eq!(later.slot, idr.slot);
    assert!(usize::from(later.slot) < slots);
    run.flush();
    assert_eq!(run.out, [0, 4, 8, 12]);
}

#[test]
fn non_reference_fields_go_out_as_one_picture() {
    let mut run = Run::new(sequence(1, 1, true));
    run.picture(&frame('D', 0, 0, true));
    run.picture(&frame('P', 1, 8, true));
    // Full: a non-reference field pair before the frame waiting goes out at once, as a pair.
    run.picture(&field('B', 2, 4, false, false));
    assert_eq!(run.out, [0], "the first field waits for its second");
    let second = run.begin(&field('B', 2, 5, false, true));
    assert!(second.second_field);
    let out = run.dpb.end_picture().unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!((out[0].order.top, out[0].order.bottom), (Some(4), Some(5)));
    // A lone field goes out alone when the next picture doesn't pair with it.
    run.picture(&field('B', 2, 6, false, true));
    let next = run.begin(&frame('B', 2, 7, false));
    assert_eq!(next.output.len(), 1);
    assert_eq!(
        (next.output[0].order.top, next.output[0].order.bottom),
        (None, Some(6))
    );
    run.end();
}

#[test]
fn misuse_and_changes_without_an_idr_picture_are_refused() {
    let mut run = Run::new(sequence(2, 2, false));
    assert!(run.dpb.end_picture().is_err());
    run.begin(&frame('D', 0, 0, true));
    assert!(
        run.dpb
            .begin_picture(&run.sps, &frame('P', 1, 2, true))
            .is_err()
    );
    run.end();
    let other = sequence(3, 3, false);
    let before = run.dpb.clone().references();
    assert!(
        run.dpb
            .begin_picture(&other, &frame('P', 1, 2, true))
            .is_err()
    );
    assert_eq!(run.dpb.references(), before, "left as it was");
    run.picture(&frame('P', 1, 2, true));
}

#[test]
fn a_new_bit_depth_changes_the_buffer_as_a_new_size_does() {
    for depths in [(2, 2), (0, 1), (1, 0)] {
        let mut run = Run::new(sequence(2, 4, false));
        run.picture(&frame('D', 0, 0, true));
        run.picture(&frame('P', 1, 4, true));
        assert_eq!(run.out, [], "both wait");
        (
            run.sps.bit_depth_luma_minus8,
            run.sps.bit_depth_chroma_minus8,
        ) = depths;
        let before = run.dpb.references();
        let refused = run.dpb.begin_picture(&run.sps, &frame('P', 2, 8, true));
        assert!(refused.is_err(), "no IDR picture begins the new depth");
        assert_eq!(run.dpb.references(), before, "left as it was");
        run.picture(&frame('D', 0, 0, true));
        assert_eq!(run.out, [0, 4], "put out at the IDR picture");
    }
}

#[test]
fn a_picture_whose_marking_fails_is_dropped() {
    let mut run = Run::new(sequence(2, 4, false));
    run.picture(&frame('D', 0, 0, true));
    run.picture(&frame('P', 1, 4, true));
    let bad = with_ops(frame('P', 2, 8, true), &[Mmco::UnmarkShortTerm(5)]);
    let slot = run.begin(&bad).slot;
    assert!(run.dpb.end_picture().is_err());
    assert_eq!(run.marked(), [(0, SHORT, SHORT), (1, SHORT, SHORT)]);
    assert!(
        run.dpb.store(usize::from(slot)).is_none(),
        "its slot is free"
    );
    run.picture(&frame('P', 2, 8, true));
    run.flush();
    assert_eq!(run.out, [0, 4, 8]);
}

#[test]
fn a_stream_may_start_at_a_picture_that_isnt_idr() {
    let mut run = Run::new(sequence(2, 4, false));
    let first = run.picture(&frame('I', 5, 10, true));
    assert!(first.references.is_empty() && first.output.is_empty());
    let b = run.begin(&frame('B', 6, 6, false));
    assert!(
        b.references.iter().all(|r| !r.non_existing),
        "no gap inferred"
    );
    run.end();
    run.flush();
    assert_eq!(run.out, [6, 10]);
}

#[test]
fn a_stream_started_midway_may_name_the_pictures_before_it() {
    let mut run = Run::new(sequence(3, 4, false));
    run.picture(&frame('I', 5, 10, true));
    // Frame 6 unmarks frame 4 (picture number 6 - 1 - 1), from before the start.
    run.picture(&with_ops(
        frame('P', 6, 16, true),
        &[Mmco::UnmarkShortTerm(1), Mmco::UnmarkLongTerm(0)],
    ));
    assert_eq!(run.marked(), [(5, SHORT, SHORT), (6, SHORT, SHORT)]);
    // Frame 7 predicts from frame 4, then from frame 6.
    let mut p = frame('P', 7, 20, true);
    p.num_ref_idx_l0_active_minus1 = 1;
    p.modifications_l0 = vec![ListModification::Subtract(2), ListModification::Add(1)];
    p.ref_pic_list_modification_l0 = true;
    run.begin(&p);
    let l0 = run.dpb.lists(&p).unwrap().l0;
    assert!(l0[0].is_none() && l0[1].is_some(), "{l0:?}");
    run.end();
    // From an IDR picture on, nothing is missing.
    run.picture(&frame('D', 0, 0, true));
    run.begin(&with_ops(
        frame('P', 1, 4, true),
        &[Mmco::UnmarkShortTerm(5)],
    ));
    assert!(run.dpb.end_picture().is_err());
    run.flush();
    assert_eq!(run.out, [10, 16, 20, 0]);
}

#[test]
fn level_frames_take_the_largest_level_for_one_the_table_lacks() {
    let mut s = sequence(1, 4, false);
    // 64 × 64 macroblocks.
    (s.pic_width_in_mbs_minus1, s.pic_height_in_map_units_minus1) = (63, 63);
    s.level_idc = 40; // MaxDpbMbs 32,768: 8 frames
    assert_eq!(level_frames(&s), 8);
    s.level_idc = 255; // 696,320 ÷ 4,096 = 170, at most 16
    assert_eq!(level_frames(&s), 16);
    s.level_idc = 10; // 396: none, but never fewer than the references, nor than 1
    assert_eq!(level_frames(&s), 1);
    s.max_num_ref_frames = 3;
    assert_eq!(level_frames(&s), 3);
}

#[test]
fn a_cap_on_frames_puts_pictures_out_sooner() {
    // A buffer of 4 frames holds the pictures back until the stream ends; capped at 2, the
    // first two go out as the B pictures come.
    let pictures = [
        frame('D', 0, 0, true),
        frame('P', 1, 6, true),
        frame('B', 2, 2, false),
        frame('B', 2, 4, false),
    ];
    for (cap, out) in [(None, &[][..]), (Some(2), &[0, 2][..])] {
        let mut run = Run::new(sequence(1, 4, false));
        run.dpb.set_most_frames(cap);
        for p in &pictures {
            run.picture(p);
        }
        assert_eq!(run.out, out, "{cap:?}");
        run.flush();
        assert_eq!(run.out, [0, 2, 4, 6]);
    }
}
