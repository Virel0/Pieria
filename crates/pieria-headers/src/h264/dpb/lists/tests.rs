use crate::h264::build::{poc_type_0, sps, sps_fields};
use crate::h264::dpb::store::{Field, Store};
use crate::h264::dpb::tests::{Run, SHORT, field, frame, sequence};
use crate::h264::dpb::{Dpb, ListEntry, Marking, Structure};
use crate::h264::slice::{ListModification, SliceHeader};
use crate::h264::sps::Sps;

const fn long(idx: u32) -> Option<Marking> {
    Some(Marking::LongTerm(idx))
}

/// Puts a stored picture straight into a slot: each field decoded if it has an order count.
fn put(
    dpb: &mut Dpb,
    slot: usize,
    frame_num: u32,
    marking: [Option<Marking>; 2],
    order: [Option<i32>; 2],
) {
    let field = |marking, order: Option<i32>| Field {
        decoded: order.is_some(),
        marking,
        order,
    };
    dpb.stores[slot] = Some(Store {
        top: field(marking[0], order[0]),
        bottom: field(marking[1], order[1]),
        frame_num,
        reference: true,
        non_existing: false,
        needed_for_output: false,
        in_dpb: true,
    });
}

/// A frame stored in `slot`, both fields marked alike, with order count `order`.
fn stored_frame(dpb: &mut Dpb, slot: usize, frame_num: u32, marking: Option<Marking>, order: i32) {
    put(dpb, slot, frame_num, [marking; 2], [Some(order); 2]);
}

/// `slice` with `l0` and `l1` active references and list 0's modifications.
fn active(mut slice: SliceHeader, l0: u8, l1: u8, steps: &[ListModification]) -> SliceHeader {
    slice.num_ref_idx_l0_active_minus1 = l0 - 1;
    slice.num_ref_idx_l1_active_minus1 = l1.saturating_sub(1);
    (slice.ref_pic_list_modification_l0, slice.modifications_l0) =
        (!steps.is_empty(), steps.to_vec());
    slice
}

/// The lists of `slice`, begun on `dpb` under `sps`, as (slot, structure) pairs, with "L" for
/// long-term and None for "no reference picture".
fn lists(dpb: &mut Dpb, sps: &Sps, slice: &SliceHeader) -> [Vec<Option<(u8, char)>>; 2] {
    dpb.begin_picture(sps, slice).unwrap();
    let lists = dpb.lists(slice).unwrap();
    let show = |entries: Vec<Option<ListEntry>>| {
        entries
            .into_iter()
            .map(|e| {
                e.map(|e| {
                    let c = match (e.long_term, e.structure) {
                        (true, _) => 'L',
                        (false, Structure::Frame) => 'F',
                        (false, Structure::Top) => 'T',
                        (false, Structure::Bottom) => 'B',
                    };
                    (e.slot, c)
                })
            })
            .collect()
    };
    [show(lists.l0), show(lists.l1)]
}

fn f(slot: u8) -> Option<(u8, char)> {
    Some((slot, 'F'))
}

#[test]
fn p_frames_list_short_term_by_picture_number_then_long_term() {
    // H.264's own example (8.2.4.2.1): short-term PicNum 300, 302 and 303, long-term 0 and 3.
    let s = sps(&sps_fields(77, &[], 5, &poc_type_0(4), None)); // 512 frame numbers
    let mut dpb = Dpb::new();
    stored_frame(&mut dpb, 0, 302, SHORT, 0);
    stored_frame(&mut dpb, 1, 10, long(3), 0);
    stored_frame(&mut dpb, 2, 300, SHORT, 0);
    stored_frame(&mut dpb, 3, 20, long(0), 0);
    stored_frame(&mut dpb, 4, 303, SHORT, 0);
    let [l0, l1] = lists(&mut dpb, &s, &active(frame('P', 304, 8, true), 7, 0, &[]));
    assert_eq!(
        l0,
        [f(4), f(0), f(2), Some((3, 'L')), Some((1, 'L')), None, None]
    );
    assert!(l1.is_empty());
    // Across the wrap, frame 511 is picture number -1, below frame 0.
    let mut dpb = Dpb::new();
    stored_frame(&mut dpb, 0, 511, SHORT, 0);
    stored_frame(&mut dpb, 1, 0, SHORT, 0);
    let [l0, _] = lists(&mut dpb, &s, &active(frame('P', 1, 8, true), 1, 0, &[]));
    assert_eq!(l0, [f(1)], "cut to the active references");
}

#[test]
fn p_fields_alternate_parity_from_the_current_field() {
    let s = sequence(6, 6, true);
    let mut dpb = Dpb::new();
    stored_frame(&mut dpb, 0, 1, SHORT, 0);
    put(&mut dpb, 1, 2, [SHORT, None], [Some(4), Some(5)]); // bottom field unmarked
    put(&mut dpb, 2, 3, [SHORT, None], [Some(8), None]); // the current frame's first field
    put(&mut dpb, 3, 0, [long(1); 2], [Some(0); 2]);
    put(&mut dpb, 4, 0, [long(0), None], [Some(0); 2]);
    dpb.first_field = Some(2);
    let slice = active(field('P', 3, 9, true, true), 7, 0, &[]);
    let [l0, _] = lists(&mut dpb, &s, &slice);
    // Short-term frames by FrameNumWrap, 3 2 1; bottom fields first: only frame 1 has one.
    // Long-term by index, 0 1: frame 1's bottom, then the tops.
    assert_eq!(
        l0,
        [
            Some((0, 'B')),
            Some((2, 'T')),
            Some((1, 'T')),
            Some((0, 'T')),
            Some((3, 'L')),
            Some((4, 'L')),
            Some((3, 'L')),
        ]
    );
    let lists = dpb.lists(&slice).unwrap();
    let structures: Vec<_> = lists.l0[4..].iter().map(|e| e.unwrap().structure).collect();
    assert_eq!(
        structures,
        [Structure::Bottom, Structure::Top, Structure::Top]
    );
}

#[test]
fn b_frames_list_by_order_count_around_the_current_picture() {
    let s = sequence(6, 6, false);
    let mut dpb = Dpb::new();
    stored_frame(&mut dpb, 0, 1, SHORT, 14);
    stored_frame(&mut dpb, 1, 2, SHORT, 2);
    stored_frame(&mut dpb, 2, 3, long(1), 0);
    stored_frame(&mut dpb, 3, 4, SHORT, 18);
    stored_frame(&mut dpb, 4, 5, SHORT, 6);
    let [l0, l1] = lists(&mut dpb, &s, &active(frame('B', 6, 10, false), 5, 5, &[]));
    assert_eq!(l0, [f(4), f(1), f(0), f(3), Some((2, 'L'))]);
    assert_eq!(l1, [f(0), f(3), f(4), f(1), Some((2, 'L'))]);
}

#[test]
fn list_1_swaps_its_first_two_when_it_equals_list_0() {
    let s = sequence(6, 6, false);
    let mut dpb = Dpb::new();
    stored_frame(&mut dpb, 0, 1, SHORT, 2);
    stored_frame(&mut dpb, 1, 2, SHORT, 6);
    stored_frame(&mut dpb, 2, 3, SHORT, 4);
    // All before the picture: the lists are the same, so list 1's first two swap, before it
    // is cut to its one active reference.
    let [l0, l1] = lists(&mut dpb, &s, &active(frame('B', 4, 10, false), 3, 1, &[]));
    assert_eq!((l0, l1), (vec![f(1), f(2), f(0)], vec![f(2)]));
    // One reference: nothing to swap.
    let mut dpb = Dpb::new();
    stored_frame(&mut dpb, 0, 1, SHORT, 2);
    let [l0, l1] = lists(&mut dpb, &s, &active(frame('B', 2, 10, false), 1, 1, &[]));
    assert_eq!((l0, l1), (vec![f(0)], vec![f(0)]));
}

#[test]
fn b_fields_count_an_equal_order_count_as_before() {
    let s = sequence(6, 6, true);
    let mut dpb = Dpb::new();
    stored_frame(&mut dpb, 0, 1, SHORT, 4);
    stored_frame(&mut dpb, 1, 2, SHORT, 12);
    put(&mut dpb, 2, 3, [SHORT, None], [Some(8), None]);
    dpb.first_field = Some(2);
    // The second field has the same order count as its first.
    let slice = active(field('B', 3, 8, true, true), 5, 5, &[]);
    let [l0, l1] = lists(&mut dpb, &s, &slice);
    // List 0's frames: 8 (the first field) and 4 at or before, then 12. List 1's: 12, then 8, 4.
    let fields = |v: &[(u8, char)]| v.iter().map(|&e| Some(e)).collect::<Vec<_>>();
    assert_eq!(
        l0,
        fields(&[(0, 'B'), (2, 'T'), (1, 'B'), (0, 'T'), (1, 'T')])
    );
    assert_eq!(
        l1,
        fields(&[(1, 'B'), (1, 'T'), (0, 'B'), (2, 'T'), (0, 'T')])
    );
}

#[test]
fn frames_inferred_without_order_counts_stay_out_of_b_lists() {
    let s = sequence(6, 6, false);
    let mut dpb = Dpb::new();
    stored_frame(&mut dpb, 0, 1, SHORT, 2);
    dpb.stores[1] = Some(Store::non_existing(2, None));
    let [l0, _] = lists(&mut dpb, &s, &active(frame('P', 3, 6, true), 2, 0, &[]));
    assert_eq!(l0, [f(1), f(0)], "in P lists, by picture number");
    dpb.end_picture().unwrap();
    let [l0, l1] = lists(&mut dpb, &s, &active(frame('B', 4, 4, false), 3, 3, &[]));
    assert_eq!(l0, [f(0), f(2), None]);
    assert_eq!(l1, [f(2), f(0), None]);
}

#[test]
fn modifications_move_the_pictures_they_name_to_the_front() {
    let s = sequence(6, 6, false);
    let three = |dpb: &mut Dpb| {
        for (slot, n) in [(0, 4), (1, 3), (2, 2)] {
            stored_frame(dpb, slot, n, SHORT, 0);
        }
        stored_frame(dpb, 3, 9, long(0), 0);
    };
    let mut dpb = Dpb::new();
    three(&mut dpb);
    // CurrPicNum 5: 5 - 3 = 2, then 2 + 1 = 3, then long-term 0.
    let steps = [
        ListModification::Subtract(2),
        ListModification::Add(0),
        ListModification::LongTerm(0),
    ];
    let [l0, _] = lists(&mut dpb, &s, &active(frame('P', 5, 8, true), 4, 0, &steps));
    assert_eq!(l0, [f(2), f(1), Some((3, 'L')), f(0)]);
    // The same picture may come twice: 4, 3, then 4 again.
    let mut dpb = Dpb::new();
    three(&mut dpb);
    let steps = [
        ListModification::Subtract(0),
        ListModification::Subtract(0),
        ListModification::Add(0),
    ];
    let [l0, _] = lists(&mut dpb, &s, &active(frame('P', 5, 8, true), 3, 0, &steps));
    assert_eq!(l0, [f(0), f(1), f(0)]);
    // Below 0 wraps: with CurrPicNum 1, 1 - 3 is 14, picture number -2.
    let mut dpb = Dpb::new();
    for (slot, n) in [(0, 0), (1, 15), (2, 14)] {
        stored_frame(&mut dpb, slot, n, SHORT, 0);
    }
    let steps = [ListModification::Subtract(2), ListModification::Add(0)];
    let [l0, _] = lists(&mut dpb, &s, &active(frame('P', 1, 8, true), 3, 0, &steps));
    assert_eq!(l0, [f(2), f(1), f(0)]);
}

#[test]
fn modifications_in_a_field_name_fields() {
    let s = sequence(6, 6, true);
    let mut dpb = Dpb::new();
    stored_frame(&mut dpb, 0, 1, SHORT, 0);
    // A top field, CurrPicNum 2 × 2 + 1: the frame's top field is 3, its bottom 2.
    let slice = active(
        field('P', 2, 4, true, false),
        2,
        0,
        &[ListModification::Subtract(2)],
    );
    let [l0, _] = lists(&mut dpb, &s, &slice);
    assert_eq!(l0, [Some((0, 'B')), Some((0, 'T'))]);
}

#[test]
fn modifications_naming_no_stored_reference_are_refused() {
    let s = sequence(6, 6, false);
    let mut dpb = Dpb::new();
    stored_frame(&mut dpb, 0, 1, SHORT, 0);
    dpb.stores[1] = Some(Store::non_existing(2, None));
    let refused = |dpb: &mut Dpb, step| {
        let slice = active(frame('P', 3, 8, true), 2, 0, &[step]);
        dpb.begin_picture(&s, &slice).unwrap();
        assert!(dpb.lists(&slice).is_err(), "{step:?}");
        dpb.end_picture().unwrap();
    };
    refused(&mut dpb, ListModification::Subtract(4)); // nothing at 3 - 5
    refused(&mut dpb, ListModification::Subtract(0)); // the inferred frame 2
    refused(&mut dpb, ListModification::LongTerm(0));
}

#[test]
fn lists_need_their_own_picture_begun() {
    let mut run = Run::new(sequence(2, 2, false));
    assert!(
        run.dpb.lists(&frame('P', 0, 0, true)).is_err(),
        "none begun"
    );
    run.begin(&frame('D', 0, 0, true));
    assert!(
        run.dpb.lists(&frame('P', 1, 2, true)).is_err(),
        "another frame number"
    );
    assert!(
        run.dpb.lists(&field('P', 0, 0, true, false)).is_err(),
        "a field of a frame"
    );
    // An IDR picture's slices are all IDR and intra: a P slice is another picture's.
    assert!(
        run.dpb.lists(&frame('P', 0, 0, true)).is_err(),
        "a P slice in an IDR picture"
    );
    run.end();
}

#[test]
fn pictures_before_a_stream_starts_are_missing_from_lists() {
    let mut run = Run::new(sequence(2, 4, false));
    run.picture(&frame('I', 5, 10, true));
    let b = active(frame('B', 6, 6, false), 1, 2, &[]);
    run.begin(&b);
    let lists = run.dpb.lists(&b).unwrap();
    assert_eq!(lists.l1.len(), 2);
    assert!(lists.l1[1].is_none(), "no reference picture");
    run.end();
}
