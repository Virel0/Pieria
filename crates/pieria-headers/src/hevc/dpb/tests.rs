use super::*;
use crate::hevc::build::{header, sps_with};
use crate::hevc::rps::{RpsEntry, ShortTermRps};
use crate::hevc::slice::{LongTermPic, SliceType};

/// A slice of type `nal_type` and `kind`, at LSB `lsb`, whose own short-term set holds the
/// pictures `deltas` away, used where the flag says.
fn pic(nal_type: u8, kind: SliceType, lsb: u32, deltas: &[(i32, bool)]) -> SliceHeader {
    let mut s = header(nal_type, lsb);
    s.slice_type = kind;
    let entry = |&(delta_poc, used_by_curr_pic): &(i32, bool)| RpsEntry {
        delta_poc,
        used_by_curr_pic,
    };
    let mut negative: Vec<RpsEntry> = deltas.iter().filter(|d| d.0 < 0).map(entry).collect();
    negative.sort_by_key(|e| -e.delta_poc);
    let mut positive: Vec<RpsEntry> = deltas.iter().filter(|d| d.0 > 0).map(entry).collect();
    positive.sort_by_key(|e| e.delta_poc);
    s.short_term_ref_pic_set = Some(ShortTermRps {
        inter_ref_pic_set_prediction: None,
        negative,
        positive,
    });
    s
}

/// Runs pictures through a buffer, ending each before the next, and gives the order counts of
/// those put out, flush included, and each picture's begin result.
fn run(sps: &Sps, pictures: &[SliceHeader]) -> (Vec<i32>, Vec<Option<Picture>>) {
    let mut dpb = Dpb::new();
    let mut out = Vec::new();
    let mut begun = Vec::new();
    for p in pictures {
        let picture = dpb.begin_picture(sps, p).unwrap();
        if let Some(picture) = &picture {
            out.extend(picture.output.iter().map(|o| o.poc));
            out.extend(dpb.end_picture().unwrap().iter().map(|o| o.poc));
        }
        begun.push(picture);
    }
    out.extend(dpb.flush().iter().map(|o| o.poc));
    (out, begun)
}

use SliceType::{B, I, P};

#[test]
fn a_b_pyramid_goes_out_in_order() {
    let sps = sps_with(4, 2, 0).read().unwrap();
    let stream = [
        header(NalHeader::IDR_W_RADL, 0),
        pic(NalHeader::TRAIL_R, P, 4, &[(-4, true)]),
        pic(NalHeader::TRAIL_R, B, 2, &[(-2, true), (2, true)]),
        pic(
            NalHeader::TRAIL_N,
            B,
            1,
            &[(-1, true), (1, true), (3, false)],
        ),
        pic(
            NalHeader::TRAIL_N,
            B,
            3,
            &[(-1, true), (-3, false), (1, true)],
        ),
        pic(NalHeader::TRAIL_R, P, 8, &[(-4, true)]),
    ];
    let (out, begun) = run(&sps, &stream);
    assert_eq!(out, [0, 1, 2, 3, 4, 8]);
    // Picture 1 (order count 1) refers to 0 before it and 2 after it, keeping 4.
    let b = begun[3].as_ref().unwrap();
    assert_eq!(b.poc, 1);
    let slot_of = |poc| begun.iter().flatten().find(|p| p.poc == poc).unwrap().slot;
    assert_eq!(b.rps.st_curr_before, [Some(slot_of(0))]);
    assert_eq!(b.rps.st_curr_after, [Some(slot_of(2))]);
    assert_eq!(b.rps.st_foll, [Some(slot_of(4))]);
    assert_eq!(b.references.len(), 3);
    // The last P picture keeps only 4: 0, 1, 2 and 3 have left.
    assert_eq!(begun[5].as_ref().unwrap().references.len(), 1);
}

#[test]
fn pictures_go_out_once_the_reorder_count_or_latency_is_passed() {
    // No reordering: each picture goes out as soon as it is decoded.
    let sps = sps_with(4, 0, 0).read().unwrap();
    let mut dpb = Dpb::new();
    dpb.begin_picture(&sps, &header(NalHeader::IDR_W_RADL, 0))
        .unwrap();
    assert_eq!(dpb.end_picture().unwrap(), [Output { slot: 0, poc: 0 }]);
    // Pictures at 8, 7, 6, 5, 4 after 0, reordering 4: 0 goes once five wait, 4 once five wait
    // again. With a latency of 4 (SpsMaxLatencyPictures = 4 + 1 − 1), 8 has waited for four
    // later pictures before it once 4 is decoded: everything goes, lowest first.
    let mut stream = vec![header(NalHeader::IDR_W_RADL, 0)];
    for lsb in [8, 7, 6, 5, 4] {
        stream.push(pic(NalHeader::TRAIL_N, P, lsb, &[(-(lsb as i32), true)]));
    }
    let ends = |latency_plus1| {
        let sps = sps_with(5, 4, latency_plus1).read().unwrap();
        let mut dpb = Dpb::new();
        let mut out = Vec::new();
        for p in &stream {
            dpb.begin_picture(&sps, p).unwrap();
            out.push(
                dpb.end_picture()
                    .unwrap()
                    .iter()
                    .map(|o| o.poc)
                    .collect::<Vec<_>>(),
            );
        }
        out
    };
    let none: Vec<Vec<i32>> = vec![vec![], vec![], vec![], vec![], vec![0], vec![4]];
    assert_eq!(ends(0), none);
    let latency: Vec<Vec<i32>> = vec![vec![], vec![], vec![], vec![], vec![0], vec![4, 5, 6, 7, 8]];
    assert_eq!(ends(1), latency);
}

#[test]
fn a_full_buffer_bumps_before_decoding() {
    // A buffer of 2 that reorders 1: P pictures each referring to the one before.
    let sps = sps_with(1, 1, 0).read().unwrap();
    let mut dpb = Dpb::new();
    dpb.begin_picture(&sps, &header(NalHeader::IDR_W_RADL, 0))
        .unwrap();
    assert!(dpb.end_picture().unwrap().is_empty());
    let p = dpb
        .begin_picture(&sps, &pic(NalHeader::TRAIL_R, P, 1, &[(-1, true)]))
        .unwrap()
        .unwrap();
    // 0 is a reference and waits: the buffer holds one of two, so nothing goes before.
    assert!(p.output.is_empty());
    assert_eq!(dpb.end_picture().unwrap(), [Output { slot: 0, poc: 0 }]);
    let p = dpb
        .begin_picture(&sps, &pic(NalHeader::TRAIL_R, P, 2, &[(-1, true)]))
        .unwrap()
        .unwrap();
    // 0 left the set and had gone out: its slot is free again.
    assert_eq!(p.slot, 0);
}

#[test]
fn a_stream_starting_at_a_cra_picture_skips_its_rasl_pictures() {
    let sps = sps_with(4, 2, 0).read().unwrap();
    let stream = [
        // A trailing picture before any IRAP picture: skipped.
        pic(NalHeader::TRAIL_R, P, 30, &[(-1, true)]),
        // The CRA picture keeps two pictures before it for its RASL pictures.
        pic(NalHeader::CRA, I, 40, &[(-4, false), (-8, false)]),
        pic(NalHeader::RASL_N, B, 38, &[(-2, true), (2, true)]),
        pic(NalHeader::RADL_N, B, 39, &[(1, true)]),
        pic(NalHeader::TRAIL_R, P, 44, &[(-4, true)]),
    ];
    let (out, begun) = run(&sps, &stream);
    assert!(begun[0].is_none() && begun[2].is_none());
    assert_eq!(out, [39, 40, 44]);
    let cra = begun[1].as_ref().unwrap();
    assert!(cra.no_rasl_output && cra.output_flag);
    // 8.3.3 made up the two pictures the CRA picture keeps: references, never put out.
    assert_eq!(cra.references.len(), 2);
    assert!(cra.references.iter().all(|r| r.generated && !r.long_term));
    let pocs: Vec<i32> = cra.references.iter().map(|r| r.poc).collect();
    assert!(pocs.contains(&36) && pocs.contains(&32));
    assert!(cra.rps.st_foll.iter().all(Option::is_some));
}

#[test]
fn a_cra_picture_inside_a_sequence_keeps_its_rasl_pictures() {
    let sps = sps_with(4, 2, 0).read().unwrap();
    let stream = [
        header(NalHeader::IDR_W_RADL, 0),
        pic(NalHeader::TRAIL_R, P, 4, &[(-4, true)]),
        pic(NalHeader::CRA, I, 8, &[(-4, false)]),
        pic(NalHeader::RASL_N, B, 6, &[(-2, true), (2, true)]),
        pic(NalHeader::TRAIL_R, P, 12, &[(-4, true)]),
    ];
    let (out, begun) = run(&sps, &stream);
    assert!(begun.iter().all(Option::is_some));
    assert!(!begun[2].as_ref().unwrap().no_rasl_output);
    assert_eq!(out, [0, 4, 6, 8, 12]);
}

#[test]
fn an_idr_picture_puts_out_or_drops_what_waits() {
    let sps = sps_with(4, 2, 0).read().unwrap();
    let start = [
        header(NalHeader::IDR_W_RADL, 0),
        pic(NalHeader::TRAIL_R, P, 4, &[(-4, true)]),
    ];
    let mut idr = header(NalHeader::IDR_N_LP, 0);
    let (out, begun) = run(&sps, &[start.to_vec(), vec![idr.clone()]].concat());
    assert_eq!(out, [0, 4, 0]);
    assert_eq!(begun[2].as_ref().unwrap().output.len(), 2);
    idr.no_output_of_prior_pics = true;
    let (out, _) = run(&sps, &[start.to_vec(), vec![idr]].concat());
    assert_eq!(out, [0]);
}

#[test]
fn long_term_pictures_by_lsb_or_whole_count() {
    let sps = sps_with(4, 0, 0).read().unwrap();
    let mut dpb = Dpb::new();
    let begin_end = |dpb: &mut Dpb, s: &SliceHeader| {
        let p = dpb.begin_picture(&sps, s).unwrap().unwrap();
        dpb.end_picture().unwrap();
        p
    };
    begin_end(&mut dpb, &header(NalHeader::IDR_W_RADL, 0));
    // Picture 1 keeps 0 as a long-term picture by its LSB; picture 2 by its whole count, the
    // MSB cycle 0 from 2's own.
    let mut one = pic(NalHeader::TRAIL_R, P, 1, &[]);
    one.long_term = vec![lt(0, true, None)];
    let p = begin_end(&mut dpb, &one);
    assert_eq!(p.rps.lt_curr, [Some(0)]);
    assert!(p.references.iter().any(|r| r.poc == 0 && r.long_term));
    let mut two = pic(NalHeader::TRAIL_R, P, 2, &[(-1, false)]);
    two.long_term = vec![lt(0, true, Some(0))];
    let p = begin_end(&mut dpb, &two);
    assert_eq!(p.rps.lt_curr, [Some(0)]);
    let lists = {
        let mut dpb = dpb.clone();
        let mut three = pic(NalHeader::TRAIL_R, P, 3, &[(-1, true)]);
        three.long_term = vec![lt(0, true, None)];
        three.num_ref_idx_l0_active_minus1 = 2;
        dpb.begin_picture(&sps, &three).unwrap();
        dpb.lists(&three).unwrap()
    };
    // Short-term first, long-term last, repeated to three entries.
    let longs: Vec<bool> = lists.l0.iter().map(|e| e.unwrap().long_term).collect();
    assert_eq!(longs, [false, true, false]);
    // A long-term picture whose whole count isn't stored is missing.
    let mut four = pic(NalHeader::TRAIL_R, P, 4, &[(-2, true)]);
    four.long_term = vec![lt(0, true, Some(1))];
    let p = dpb.begin_picture(&sps, &four).unwrap().unwrap();
    assert_eq!(p.rps.lt_curr, [None]);
}

/// A long-term picture given in the slice: LSB `lsb`, MSB cycle `msb` if sent.
fn lt(lsb: u32, used: bool, msb: Option<u32>) -> LongTermPic {
    LongTermPic {
        lt_idx_sps: 0,
        poc_lsb_lt: lsb,
        used_by_curr_pic_lt: used,
        delta_poc_msb_present: msb.is_some(),
        delta_poc_msb_cycle_lt: msb.unwrap_or(0),
    }
}

#[test]
fn lists_follow_the_set_and_its_modifications() {
    let sps = sps_with(4, 2, 0).read().unwrap();
    let mut dpb = Dpb::new();
    for p in [
        header(NalHeader::IDR_W_RADL, 0),
        pic(NalHeader::TRAIL_R, P, 8, &[(-8, true)]),
        pic(NalHeader::TRAIL_R, B, 4, &[(-4, true), (4, true)]),
    ] {
        dpb.begin_picture(&sps, &p).unwrap();
        dpb.end_picture().unwrap();
    }
    let mut b = pic(
        NalHeader::TRAIL_N,
        B,
        2,
        &[(-2, true), (2, true), (6, true)],
    );
    let picture = dpb.begin_picture(&sps, &b).unwrap().unwrap();
    let [s0, s4, s8] = [0, 4, 8].map(|poc| {
        picture
            .references
            .iter()
            .find(|r| r.poc == poc)
            .unwrap()
            .slot
    });
    let slots = |l: &[Option<ListEntry>]| l.iter().map(|e| e.unwrap().slot).collect::<Vec<_>>();
    b.num_ref_idx_l0_active_minus1 = 3;
    b.num_ref_idx_l1_active_minus1 = 1;
    let lists = dpb.lists(&b).unwrap();
    // List 0: before, then after, repeated (8-8); list 1: after, then before (8-10).
    assert_eq!(slots(&lists.l0), [s0, s4, s8, s0]);
    assert_eq!(slots(&lists.l1), [s4, s8]);
    b.list_entry_l0 = Some(vec![2, 2, 0, 1]);
    b.list_entry_l1 = Some(vec![2, 0]);
    let lists = dpb.lists(&b).unwrap();
    assert_eq!(slots(&lists.l0), [s8, s8, s0, s4]);
    assert_eq!(slots(&lists.l1), [s0, s4]);
    b.list_entry_l1 = Some(vec![3, 0]);
    assert!(dpb.lists(&b).is_err(), "an entry past the set's three");
    let mut other = b.clone();
    other.slice_pic_order_cnt_lsb = 3;
    assert!(dpb.lists(&other).is_err(), "another picture's slice");
}

#[test]
fn a_missing_reference_is_none_in_the_set_and_lists() {
    let sps = sps_with(4, 2, 0).read().unwrap();
    let mut dpb = Dpb::new();
    dpb.begin_picture(&sps, &header(NalHeader::IDR_W_RADL, 0))
        .unwrap();
    dpb.end_picture().unwrap();
    let p = pic(NalHeader::TRAIL_R, P, 8, &[(-4, true), (-8, true)]);
    let picture = dpb.begin_picture(&sps, &p).unwrap().unwrap();
    assert_eq!(picture.rps.st_curr_before, [None, Some(0)]);
    let lists = dpb.lists(&p).unwrap();
    assert_eq!(lists.l0, [None]);
}

#[test]
fn pictures_not_for_output_stay_in_only_as_references() {
    let sps = sps_with(4, 2, 0).read().unwrap();
    let mut hidden = pic(NalHeader::TRAIL_R, P, 4, &[(-4, true)]);
    hidden.pic_output_flag = false;
    let stream = [
        header(NalHeader::IDR_W_RADL, 0),
        hidden,
        pic(NalHeader::TRAIL_R, P, 8, &[(-4, true)]),
    ];
    let (out, begun) = run(&sps, &stream);
    assert_eq!(out, [0, 8]);
    assert!(!begun[1].as_ref().unwrap().output_flag);
}

#[test]
fn refuses_what_breaks_the_buffer_and_leaves_it_as_it_was() {
    let sps = sps_with(4, 2, 0).read().unwrap();
    let mut dpb = Dpb::new();
    assert!(dpb.end_picture().is_err());
    dpb.begin_picture(&sps, &header(NalHeader::IDR_W_RADL, 0))
        .unwrap();
    assert!(
        dpb.begin_picture(&sps, &header(NalHeader::TRAIL_R, 4))
            .is_err()
    );
    dpb.end_picture().unwrap();
    // A picture with a count a stored one has; a buffer changing inside the sequence; a
    // segment other than the first.
    assert!(
        dpb.begin_picture(&sps, &pic(NalHeader::TRAIL_R, P, 0, &[]))
            .is_err()
    );
    let other = sps_with(3, 2, 0).read().unwrap();
    assert!(
        dpb.begin_picture(&other, &pic(NalHeader::TRAIL_R, P, 4, &[(-4, true)]))
            .is_err()
    );
    let mut later = pic(NalHeader::TRAIL_R, P, 4, &[(-4, true)]);
    later.first_slice_segment_in_pic = false;
    assert!(dpb.begin_picture(&sps, &later).is_err());
    // Nothing changed: the next picture still refers to 0.
    let p = dpb
        .begin_picture(&sps, &pic(NalHeader::TRAIL_R, P, 4, &[(-4, true)]))
        .unwrap()
        .unwrap();
    assert_eq!(p.rps.st_curr_before, [Some(0)]);
    assert!(
        dpb.lists(&header(NalHeader::TRAIL_R, 4))
            .unwrap()
            .l0
            .is_empty(),
        "an I slice"
    );
}

#[test]
fn slot_counts_follow_the_buffer() {
    assert_eq!(slot_count(&sps_with(4, 2, 0).read().unwrap()), 6);
    assert_eq!(slot_count(&sps_with(15, 2, 0).read().unwrap()), MOST_SLOTS);
}
