use crate::h264::build::{sps, sps_fields};
use crate::h264::dpb::tests::{Run, SHORT, field, frame, sequence, with_ops};
use crate::h264::dpb::{Marking, RefPicMarking};
use crate::h264::slice::Mmco;
use crate::test_bits::ue;

const fn long(idx: u32) -> Option<Marking> {
    Some(Marking::LongTerm(idx))
}

fn frame_nums(run: &Run) -> Vec<u32> {
    run.marked().iter().map(|m| m.0).collect()
}

#[test]
fn the_sliding_window_drops_the_lowest_frame_num_wrap() {
    let mut run = Run::new(sequence(3, 4, false));
    run.picture(&frame('D', 0, 0, true));
    for n in 1..=3 {
        run.picture(&frame('P', n, 2 * n, true));
    }
    assert_eq!(frame_nums(&run), [1, 2, 3]);
    // Across the wrap of 16 frame numbers, 15 is older than 0 and 1.
    for n in 4..=17 {
        run.picture(&frame('P', n % 16, 2 * n, true));
    }
    assert_eq!(frame_nums(&run), [0, 1, 15]);
    // Non-reference pictures leave the marking alone.
    run.picture(&frame('B', 2, 33, false));
    assert_eq!(frame_nums(&run), [0, 1, 15]);
}

#[test]
fn a_second_field_joins_its_short_term_first_field() {
    let mut run = Run::new(sequence(1, 2, true));
    run.picture(&field('D', 0, 0, true, false));
    run.picture(&field('P', 0, 1, true, true));
    assert_eq!(run.marked(), [(0, SHORT, SHORT)], "one frame, not two");
    run.picture(&field('P', 1, 4, true, false));
    assert_eq!(
        run.marked(),
        [(1, SHORT, None)],
        "the first field pushes the frame out"
    );
    run.picture(&field('P', 1, 5, true, true));
    assert_eq!(run.marked(), [(1, SHORT, SHORT)]);
}

#[test]
fn the_sliding_window_keeps_a_long_term_field_of_the_pair_it_drops() {
    let mut run = Run::new(sequence(3, 4, true));
    run.picture(&field('D', 0, 0, true, false));
    run.picture(&field('P', 0, 1, true, true));
    run.picture(&field('P', 1, 4, true, false));
    // Operation 3 on picture number 2 (2 * 1): the top field of frame 1 only.
    run.picture(&with_ops(
        field('P', 1, 5, true, true),
        &[
            Mmco::MaxLongTermFrameIdx(1),
            Mmco::ShortTermToLongTerm(0, 0),
        ],
    ));
    assert_eq!(run.marked(), [(0, SHORT, SHORT), (1, long(0), SHORT)]);
    run.picture(&field('P', 2, 8, true, false));
    run.picture(&field('P', 2, 9, true, true));
    run.picture(&field('P', 3, 12, true, false));
    // Frame 1 has the oldest short-term field; its long-term top field stays.
    assert_eq!(
        run.marked(),
        [(1, long(0), None), (2, SHORT, SHORT), (3, SHORT, None)]
    );
}

#[test]
fn operations_mark_frames_as_they_say() {
    let mut run = Run::new(sequence(4, 4, false));
    let mut idr = frame('D', 0, 0, true);
    idr.dec_ref_pic_marking = Some(RefPicMarking::Idr {
        no_output_of_prior_pics: false,
        long_term_reference: true,
    });
    run.picture(&idr);
    assert_eq!(run.marked(), [(0, long(0), long(0))]);
    run.picture(&with_ops(
        frame('P', 1, 2, true),
        &[Mmco::MaxLongTermFrameIdx(3)],
    ));
    // Operation 3: frame 1 (picture number 2 - 0 - 1) becomes long-term at 1.
    run.picture(&with_ops(
        frame('P', 2, 4, true),
        &[Mmco::ShortTermToLongTerm(0, 1)],
    ));
    run.picture(&with_ops(
        frame('P', 3, 6, true),
        &[Mmco::CurrentToLongTerm(2)],
    ));
    assert_eq!(
        run.marked(),
        [
            (0, long(0), long(0)),
            (1, long(1), long(1)),
            (2, SHORT, SHORT),
            (3, long(2), long(2)),
        ]
    );
    // Operations 2 and 1: long-term picture 1, and frame 2 (picture number 4 - 1 - 1).
    let ops = [Mmco::UnmarkLongTerm(1), Mmco::UnmarkShortTerm(1)];
    run.picture(&with_ops(frame('P', 4, 8, true), &ops));
    assert_eq!(frame_nums(&run), [0, 3, 4]);
    // Operation 4: long-term indices past 0 go.
    run.picture(&with_ops(
        frame('P', 5, 10, true),
        &[Mmco::MaxLongTermFrameIdx(1)],
    ));
    assert_eq!(frame_nums(&run), [0, 4, 5]);
    // Operation 5: everything goes, and the picture is frame 0 from then on.
    run.picture(&with_ops(frame('P', 6, 12, true), &[Mmco::UnmarkAll]));
    assert_eq!(run.marked(), [(0, SHORT, SHORT)]);
    // With no long-term indices left, operations 3 and 6 are refused.
    let refused = |run: &mut Run, op| {
        run.begin(&with_ops(frame('P', 1, 2, true), &[op]));
        assert!(run.dpb.end_picture().is_err(), "{op:?}");
    };
    refused(&mut run, Mmco::CurrentToLongTerm(0));
    refused(&mut run, Mmco::ShortTermToLongTerm(0, 0));
    refused(&mut run, Mmco::UnmarkLongTerm(0));
    refused(&mut run, Mmco::UnmarkShortTerm(3));
}

#[test]
fn a_long_term_index_moves_to_the_picture_given_it() {
    let mut run = Run::new(sequence(2, 2, false));
    let mut idr = frame('D', 0, 0, true);
    idr.dec_ref_pic_marking = Some(RefPicMarking::Idr {
        no_output_of_prior_pics: false,
        long_term_reference: true,
    });
    run.picture(&idr);
    run.picture(&with_ops(
        frame('P', 1, 2, true),
        &[Mmco::CurrentToLongTerm(0)],
    ));
    assert_eq!(
        run.marked(),
        [(1, long(0), long(0))],
        "the IDR frame lost index 0"
    );
    run.picture(&frame('P', 2, 4, true));
    run.picture(&with_ops(
        frame('P', 3, 6, true),
        &[Mmco::ShortTermToLongTerm(0, 0)],
    ));
    assert_eq!(run.marked(), [(2, long(0), long(0)), (3, SHORT, SHORT)]);
    // An index past MaxLongTermFrameIdx is refused.
    run.begin(&with_ops(
        frame('P', 4, 8, true),
        &[Mmco::CurrentToLongTerm(1)],
    ));
    assert!(run.dpb.end_picture().is_err());
}

#[test]
fn operations_in_a_field_act_on_single_fields() {
    let mut run = Run::new(sequence(2, 2, true));
    run.picture(&frame('D', 0, 0, true));
    // A top field: CurrPicNum is 2 × 1 + 1; the IDR frame's top field is 1, its bottom 0.
    run.picture(&with_ops(
        field('P', 1, 4, true, false),
        &[Mmco::UnmarkShortTerm(2)],
    ));
    assert_eq!(run.marked(), [(0, SHORT, None), (1, SHORT, None)]);
    // The bottom field: its first field is picture number 2 × 1, below it.
    run.picture(&with_ops(
        field('P', 1, 5, true, true),
        &[Mmco::UnmarkShortTerm(0)],
    ));
    assert_eq!(run.marked(), [(0, SHORT, None), (1, None, SHORT)]);
}

#[test]
fn too_many_references_are_refused() {
    let mut run = Run::new(sequence(2, 2, false));
    let mut idr = frame('D', 0, 0, true);
    idr.dec_ref_pic_marking = Some(RefPicMarking::Idr {
        no_output_of_prior_pics: false,
        long_term_reference: true,
    });
    run.picture(&idr);
    let ops = [Mmco::MaxLongTermFrameIdx(2), Mmco::CurrentToLongTerm(1)];
    run.picture(&with_ops(frame('P', 1, 2, true), &ops));
    // Two long-term frames: the sliding window has nothing to drop.
    run.begin(&frame('P', 2, 4, true));
    assert!(run.dpb.end_picture().is_err());
    // An adaptive marking that drops nothing leaves three.
    run.begin(&with_ops(frame('P', 2, 4, true), &[]));
    assert!(run.dpb.end_picture().is_err());
    assert_eq!(frame_nums(&run), [0, 1]);
}

/// A sequence whose order counts follow frame numbers (type 2), with `log2_minus4` + 4 bits of
/// frame number and gaps allowed.
fn counted_from_frame_num(refs: u8, log2_minus4: u64) -> crate::h264::sps::Sps {
    let mut s = sps(&sps_fields(77, &[], log2_minus4, &[ue(2)], None));
    (s.max_num_ref_frames, s.gaps_in_frame_num_allowed) = (refs, true);
    s
}

#[test]
fn a_gap_in_frame_num_infers_the_frames_left_out() {
    let mut run = Run::new(counted_from_frame_num(3, 0));
    run.picture(&frame('D', 0, 0, true));
    run.picture(&frame('P', 1, 0, true));
    let picture = run.begin(&frame('P', 5, 0, true));
    let inferred: Vec<_> = picture
        .references
        .iter()
        .map(|r| (r.frame_num, r.non_existing, r.order.top))
        .collect();
    // Three inferred: frames 0 and 1 pushed out; type 2 counts them as references, 2 × FrameNum.
    assert_eq!(
        inferred,
        [(2, true, Some(4)), (3, true, Some(6)), (4, true, Some(8))]
    );
    assert_eq!(picture.order.picture(), 10);
    run.end();
    assert_eq!(frame_nums(&run), [3, 4, 5]);
    run.flush();
    assert_eq!(run.out, [0, 2, 10], "inferred frames aren't put out");
}

#[test]
fn a_long_gap_leaves_its_last_frames() {
    let mut run = Run::new(counted_from_frame_num(3, 12)); // 65536 frame numbers
    run.picture(&frame('D', 0, 0, true));
    run.picture(&frame('P', 1, 0, true));
    let picture = run.begin(&frame('P', 60_000, 0, true));
    let mut inferred: Vec<_> = picture
        .references
        .iter()
        .map(|r| (r.frame_num, r.order.top))
        .collect();
    inferred.sort_unstable();
    assert_eq!(
        inferred,
        [
            (59_997, Some(119_994)),
            (59_998, Some(119_996)),
            (59_999, Some(119_998))
        ]
    );
    run.end();
    run.flush();
    assert_eq!(run.out, [0, 2, 120_000]);
}

#[test]
fn a_gap_after_a_non_reference_picture_moves_prev_ref_frame_num() {
    let mut run = Run::new(sequence(3, 4, false));
    run.picture(&frame('D', 0, 0, true));
    run.picture(&frame('P', 1, 4, true));
    // A non-reference picture after a lost reference frame 2: frame 2 is inferred.
    let b = run.picture(&frame('B', 3, 2, false));
    assert_eq!(b.references.len(), 3);
    let p = run.picture(&frame('P', 3, 8, true));
    assert_eq!(
        p.references.len(),
        3,
        "frame 3 follows inferred frame 2: no new gap"
    );
    assert!(
        p.references
            .iter()
            .any(|r| r.non_existing && r.order.top.is_none())
    );
}

#[test]
fn a_gap_with_only_long_term_references_is_refused() {
    let mut run = Run::new(counted_from_frame_num(1, 0));
    let mut idr = frame('D', 0, 0, true);
    idr.dec_ref_pic_marking = Some(RefPicMarking::Idr {
        no_output_of_prior_pics: false,
        long_term_reference: true,
    });
    run.picture(&idr);
    assert!(
        run.dpb
            .begin_picture(&run.sps, &frame('P', 2, 0, true))
            .is_err()
    );
    assert_eq!(run.marked(), [(0, long(0), long(0))], "left as it was");
}
