//! A picture's beginning where it goes wrong, and what its slices are told of their references.

use pieria_core::{Error, Limits};
use pieria_headers::hevc::{
    LongTermPic, NalHeader, RpsEntry, ShortTermRps, SliceType, parse_picture, parse_sequence,
    parse_slice_header,
};
use pieria_headers::nal::annex_b;

use super::*;
use crate::Frame;
use crate::craft::{Config, stream};

#[test]
fn a_picture_refused_for_its_layout_leaves_the_decoder_usable() {
    // 1024 coding tree blocks take more than the limit; one takes far less.
    let limits = Limits {
        max_allocation: 4096,
        ..Limits::default()
    };
    let of_size = |size| {
        stream(&Config {
            size,
            ..Config::default()
        })
    };
    let mut d = Decoder::new(&limits);
    let mut frames = 0;
    let mut sink = |_: &Frame<'_>| {
        frames += 1;
        Ok(())
    };
    let refused = annex_b(&of_size([512, 512]))
        .into_iter()
        .find_map(|nal| d.push(nal, &mut sink).err());
    assert!(
        matches!(refused, Some(DecodeError::Stream(Error::TooLarge { .. }))),
        "{refused:?}"
    );
    for nal in annex_b(&of_size([16, 16])) {
        d.push(nal, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    assert_eq!((d.stats().dropped_pictures, frames), (0, 1));
}

#[test]
fn a_slices_references_carry_their_marking() {
    // Two pictures, then a P slice referring to the second as a short-term picture and to the
    // first as a long-term one: 8.5.3.2.7 to 8.5.3.2.9 ask which is which.
    let limits = Limits::default();
    let bytes = stream(&Config::default());
    let units = annex_b(&bytes);
    let mut sps = parse_sequence(units[1], &limits).unwrap();
    for s in &mut sps.sub_layer_ordering {
        s.max_dec_pic_buffering_minus1 = 4;
    }
    let pps = Arc::new(parse_picture(units[2], &sps).unwrap());
    let sps = Arc::new(sps);
    let idr = parse_slice_header(units[3], &sps, &pps, None, &limits).unwrap();
    let after = |lsb: u32, negative: &[i32], long_term: &[u32]| {
        let mut h = idr.clone();
        h.nal.nal_unit_type = NalHeader::TRAIL_R;
        h.slice_type = SliceType::P;
        h.slice_pic_order_cnt_lsb = lsb;
        h.num_ref_idx_l0_active_minus1 = (negative.len() + long_term.len() - 1) as u8;
        h.short_term_ref_pic_set = Some(ShortTermRps {
            negative: negative
                .iter()
                .map(|&delta_poc| RpsEntry {
                    delta_poc,
                    used_by_curr_pic: true,
                })
                .collect(),
            ..ShortTermRps::default()
        });
        h.long_term = long_term
            .iter()
            .map(|&poc_lsb_lt| LongTermPic {
                lt_idx_sps: 0,
                poc_lsb_lt,
                used_by_curr_pic_lt: true,
                delta_poc_msb_present: false,
                delta_poc_msb_cycle_lt: 0,
            })
            .collect();
        h
    };
    let mut d = Decoder::new(&limits);
    let mut sink = |_: &Frame<'_>| Ok(());
    for h in [idr.clone(), after(1, &[-1], &[])] {
        d.begin_picture(sps.clone(), pps.clone(), &h, &mut sink)
            .unwrap();
        d.end_picture(&mut sink).unwrap();
    }
    let header = after(2, &[-1], &[0]);
    d.begin_picture(sps, pps, &header, &mut sink).unwrap();
    let current = d.current.take().unwrap();
    let refs = d.references(&current, &header).unwrap();
    let described: Vec<(i32, bool)> = refs.entries[0]
        .iter()
        .take(2)
        .map(|e| (e.poc, e.long_term))
        .collect();
    assert_eq!(described, [(1, false), (0, true)]);
    assert_eq!(d.stats().missing_references, 0);
}

#[test]
fn references_made_up_share_one_grey_picture() {
    // A CRA picture that starts a stream and keeps four pictures before it for later ones: all
    // four are made up (8.3.3), each with its own order count. Kept apart, the 15 there may be
    // at each such picture would all live as long as pictures waiting for a worker name them.
    let limits = Limits::default();
    let bytes = stream(&Config::default());
    let units = annex_b(&bytes);
    let mut sps = parse_sequence(units[1], &limits).unwrap();
    for s in &mut sps.sub_layer_ordering {
        s.max_dec_pic_buffering_minus1 = 5;
    }
    let pps = Arc::new(parse_picture(units[2], &sps).unwrap());
    let sps = Arc::new(sps);
    let idr = parse_slice_header(units[3], &sps, &pps, None, &limits).unwrap();
    let keeping = |kind: u8, lsb: u32, deltas: std::ops::RangeInclusive<i32>, used: bool| {
        let mut h = idr.clone();
        h.nal.nal_unit_type = kind;
        h.slice_pic_order_cnt_lsb = lsb;
        h.short_term_ref_pic_set = Some(ShortTermRps {
            negative: deltas
                .map(|n| RpsEntry {
                    delta_poc: -n,
                    used_by_curr_pic: used,
                })
                .collect(),
            ..ShortTermRps::default()
        });
        h
    };
    let mut d = Decoder::new(&limits);
    let mut sink = |_: &Frame<'_>| Ok(());
    let cra = keeping(NalHeader::CRA, 0, 1..=4, false);
    d.begin_picture(sps.clone(), pps.clone(), &cra, &mut sink)
        .unwrap();
    d.end_picture(&mut sink).unwrap();
    let mut header = keeping(NalHeader::TRAIL_R, 1, 1..=5, true);
    header.slice_type = SliceType::P;
    header.num_ref_idx_l0_active_minus1 = 4;
    d.begin_picture(sps, pps, &header, &mut sink).unwrap();
    let current = d.current.take().unwrap();
    let refs = d.references(&current, &header).unwrap();
    let pocs: Vec<i32> = refs.entries[0].iter().take(5).map(|e| e.poc).collect();
    assert_eq!(pocs, [0, -1, -2, -3, -4]);
    assert_eq!(d.stats().missing_references, 0);
    let [_, first, others @ ..] = &refs.lists[0][..] else {
        panic!("no references");
    };
    assert_eq!(others.len(), 3);
    assert!(others.iter().all(|p| Arc::ptr_eq(p, first)));
}

#[test]
fn what_stands_for_a_lost_picture() {
    // Decoded pictures 0, 4 and 8, then one referring to some of them and to others never sent.
    let limits = Limits::default();
    let bytes = stream(&Config::default());
    let units = annex_b(&bytes);
    let mut sps = parse_sequence(units[1], &limits).unwrap();
    for s in &mut sps.sub_layer_ordering {
        s.max_dec_pic_buffering_minus1 = 5;
    }
    let pps = Arc::new(parse_picture(units[2], &sps).unwrap());
    let sps = Arc::new(sps);
    let idr = parse_slice_header(units[3], &sps, &pps, None, &limits).unwrap();
    let entries = |deltas: &[i32]| -> Vec<RpsEntry> {
        deltas
            .iter()
            .map(|&delta_poc| RpsEntry {
                delta_poc,
                used_by_curr_pic: true,
            })
            .collect()
    };
    let referring = |lsb: u32, negative: &[i32], positive: &[i32]| {
        let mut h = idr.clone();
        h.nal.nal_unit_type = NalHeader::TRAIL_R;
        h.slice_type = SliceType::P;
        h.slice_pic_order_cnt_lsb = lsb;
        h.num_ref_idx_l0_active_minus1 = (negative.len() + positive.len() - 1) as u8;
        h.short_term_ref_pic_set = Some(ShortTermRps {
            negative: entries(negative),
            positive: entries(positive),
            ..ShortTermRps::default()
        });
        h
    };
    // The order counts its list then names, and whether each picture is the one it says.
    let named = |lsb, negative: &[i32], positive: &[i32]| -> Vec<i32> {
        let mut d = Decoder::new(&limits);
        let mut sink = |_: &Frame<'_>| Ok(());
        for h in [
            idr.clone(),
            referring(4, &[-4], &[]),
            referring(8, &[-4, -8], &[]),
        ] {
            d.begin_picture(sps.clone(), pps.clone(), &h, &mut sink)
                .unwrap();
            d.end_picture(&mut sink).unwrap();
        }
        let header = referring(lsb, negative, positive);
        d.begin_picture(sps.clone(), pps.clone(), &header, &mut sink)
            .unwrap();
        let current = d.current.take().unwrap();
        let refs = d.references(&current, &header).unwrap();
        assert_eq!(d.stats().missing_references, 1);
        assert_eq!(
            refs.no_backward,
            refs.lists[0].iter().all(|p| p.poc <= lsb as i32)
        );
        let entries = refs.entries[0].iter().zip(&refs.lists[0]);
        entries
            .map(|(e, picture)| {
                assert_eq!(e.poc, picture.poc);
                e.poc
            })
            .collect()
    };
    // Picture 5's list names 3, which is lost, 0, and 8: 8 is nearer than 0.
    assert_eq!(named(5, &[-2, -5], &[3]), [8, 0, 8]);
    // 4 and 8 are as near to picture 6 as each other: the earlier stands for 3.
    assert_eq!(named(6, &[-2, -3], &[2]), [4, 4, 8]);
    // 4 is nearest to picture 5 but isn't among its references.
    assert_eq!(named(5, &[-1, -2], &[]), [4, 4]);
    assert_eq!(named(5, &[-2, -5], &[]), [0, 0]);
    // With no reference left, the last picture decoded stands for it.
    assert_eq!(named(5, &[-2], &[]), [8]);
}

#[test]
fn a_slice_kept_for_a_worker_holds_no_more_than_is_counted() {
    // A header's lists may take many times the bits that sent them, an entry point up to 32
    // for one: what `Job::held` doesn't count mustn't be kept.
    let limits = Limits::default();
    let bytes = stream(&Config::default());
    let units = annex_b(&bytes);
    let sps = parse_sequence(units[1], &limits).unwrap();
    let pps = parse_picture(units[2], &sps).unwrap();
    let mut header = parse_slice_header(units[3], &sps, &pps, None, &limits).unwrap();
    header.entry_point_offset_minus1 = vec![0; 1000];
    header.pred_weight_table = Some(Default::default());
    header.list_entry_l0 = Some(vec![0; 15]);
    header.list_entry_l1 = Some(vec![0; 15]);
    header.short_term_ref_pic_set = Some(ShortTermRps::default());
    let mut d = Decoder::new(&limits);
    let mut sink = |_: &Frame<'_>| Ok(());
    d.begin_picture(Arc::new(sps), Arc::new(pps), &header, &mut sink)
        .unwrap();
    d.take_segment(units[3], header);
    let current = d.current.take().unwrap();
    let kept = current.independent().unwrap();
    assert_eq!(kept.entry_point_offset_minus1.capacity(), 0);
    assert!(kept.pred_weight_table.is_none());
    assert!(kept.list_entry_l0.is_none() && kept.list_entry_l1.is_none());
    assert!(kept.short_term_ref_pic_set.is_none() && kept.long_term.capacity() == 0);
}

#[test]
fn a_picture_dropped_undecoded_is_given_up() {
    // A job dropped without a worker running it, as when every worker has stopped and the
    // queue goes with it, leaves its picture finished, if empty, rather than waited for.
    let limits = Limits::default();
    let bytes = stream(&Config::default());
    let units = annex_b(&bytes);
    let sps = parse_sequence(units[1], &limits).unwrap();
    let pps = parse_picture(units[2], &sps).unwrap();
    let header = parse_slice_header(units[3], &sps, &pps, None, &limits).unwrap();
    let mut d = Decoder::new(&limits);
    let mut sink = |_: &Frame<'_>| Ok(());
    d.begin_picture(Arc::new(sps), Arc::new(pps), &header, &mut sink)
        .unwrap();
    let current = d.current.take().unwrap();
    let job = d.job(current);
    let picture = Arc::clone(&job.picture);
    assert!(!picture.finished());
    drop(job);
    assert!(picture.finished());
}
