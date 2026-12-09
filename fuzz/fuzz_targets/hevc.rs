//! Reads any bytes as an HEVC stream the way a decoder handing slices to a GPU would: split into
//! NAL units by start codes, and video, sequence and picture parameter sets read and kept by
//! their IDs, each picture parameter set with the sequence parameter set it names, and each
//! slice segment header with the parameter sets it names (a dependent one with the last
//! independent one). Nothing panics; a sequence parameter set that reads describes a picture
//! with some size within the limits, coding tree blocks of 16 to 64 and short-term sets within
//! its buffer; a picture parameter set's tiles cover its picture; a slice header's data starts
//! on a byte inside its NAL unit, and its list entries name pictures of its set.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_headers::hevc::{
    NalHeader, Pps, SliceHeader, Sps, nal_header, parse_picture, parse_sequence,
    parse_slice_header, parse_video, picture_ids, slice_pps_id,
};
use pieria_headers::nal::annex_b;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_elements: 1 << 16,
        ..Limits::default()
    };
    let mut sequences: Vec<Option<Sps>> = vec![None; 16];
    let mut pictures: Vec<Option<Pps>> = vec![None; 64];
    let mut independent: Option<SliceHeader> = None;
    for nal in annex_b(data) {
        let Ok(header) = nal_header(nal) else { continue };
        match header.nal_unit_type {
            NalHeader::VPS => {
                if let Ok(v) = parse_video(nal, &limits) {
                    assert!(v.sub_layer_ordering.len() == usize::from(v.vps_max_sub_layers_minus1) + 1);
                }
            }
            NalHeader::SPS => {
                let Ok(s) = parse_sequence(nal, &limits) else { continue };
                check_sequence(&s, &limits);
                if let Some(slot) = sequences.get_mut(usize::from(s.sps_seq_parameter_set_id)) {
                    *slot = Some(s);
                }
            }
            NalHeader::PPS => {
                let Ok((id, sps_id)) = picture_ids(nal) else { continue };
                let Some(Some(sps)) = sequences.get(usize::from(sps_id)) else { continue };
                let Ok(p) = parse_picture(nal, sps) else { continue };
                if let Some(t) = &p.tiles {
                    let widths: u32 = t.column_widths(sps).iter().sum();
                    let heights: u32 = t.row_heights(sps).iter().sum();
                    assert_eq!((widths, heights), (sps.pic_width_in_ctbs(), sps.pic_height_in_ctbs()));
                    assert!(t.column_widths(sps).iter().chain(&t.row_heights(sps)).all(|&n| n > 0));
                }
                let _ = p.scaling_lists(sps);
                if let Some(slot) = pictures.get_mut(usize::from(id)) {
                    *slot = Some(p);
                }
            }
            _ if header.is_slice() => {
                let Ok(id) = slice_pps_id(nal) else { continue };
                let Some(Some(pps)) = pictures.get(usize::from(id)) else { continue };
                let sps_id = usize::from(pps.pps_seq_parameter_set_id);
                let Some(Some(sps)) = sequences.get(sps_id) else { continue };
                // The picture parameter set was read with the sequence parameter set then
                // under its ID; a later one may differ, which the slice must survive too.
                let Ok(s) = parse_slice_header(nal, sps, pps, independent.as_ref(), &limits) else {
                    continue;
                };
                check_slice(&s, sps, nal);
                if !s.dependent_slice_segment {
                    independent = Some(s);
                }
            }
            _ => {}
        }
    }
});

fn check_slice(s: &SliceHeader, sps: &Sps, nal: &[u8]) {
    let bytes = u64::try_from(nal.len()).unwrap();
    assert!(s.header_bits % 8 == 0 && s.header_bits <= bytes * 8);
    assert!(s.data_offset >= s.header_bits / 8 && s.data_offset <= bytes);
    let total = s.num_pic_total_curr(sps);
    for entries in [&s.list_entry_l0, &s.list_entry_l1].into_iter().flatten() {
        assert!(entries.iter().all(|&e| usize::from(e) < total));
    }
    assert!(s.num_ref_idx_l0_active_minus1 <= 14 && s.num_ref_idx_l1_active_minus1 <= 14);
}

fn check_sequence(s: &Sps, limits: &Limits) {
    let (width, height) = s.cropped_size();
    assert!(width > 0 && height > 0);
    let min_cb = u64::from(s.min_cb_log2_size());
    let blocks = (u64::from(s.pic_width_in_luma_samples) >> min_cb)
        * (u64::from(s.pic_height_in_luma_samples) >> min_cb);
    assert!(blocks > 0 && blocks <= limits.max_elements);
    assert!((4..=6).contains(&s.ctb_log2_size()));
    let buffer = usize::from(s.highest_ordering().max_dec_pic_buffering_minus1);
    assert!(buffer <= 15);
    for set in &s.short_term_ref_pic_sets {
        assert!(set.num_delta_pocs() <= buffer);
        assert!(set.negative.iter().all(|e| e.delta_poc < 0));
        assert!(set.positive.iter().all(|e| e.delta_poc > 0));
        assert!(set.negative.windows(2).all(|w| w[0].delta_poc > w[1].delta_poc));
        assert!(set.positive.windows(2).all(|w| w[0].delta_poc < w[1].delta_poc));
    }
}
