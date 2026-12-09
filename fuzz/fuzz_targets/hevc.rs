//! Reads any bytes as an HEVC stream the way a decoder handing slices to a GPU would: split into
//! NAL units by start codes, and video, sequence and picture parameter sets read and kept by
//! their IDs, each picture parameter set with the sequence parameter set it names, and each
//! slice segment header with the parameter sets it names (a dependent one with the last
//! independent one). Nothing panics; a sequence parameter set that reads describes a picture
//! with some size within the limits, coding tree blocks of 16 to 64 and short-term sets within
//! its buffer; a picture parameter set's tiles cover its picture; a slice header's data starts
//! on a byte inside its NAL unit, and its list entries name pictures of its set. Each picture
//! goes through the decoded picture buffer, with every slice's lists: slots stay below the
//! sequence's slot count, references are distinct slots, lists are as long as the slice's
//! active references and name references only, and the buffer puts out only pictures begun,
//! each once, never handing on a slot whose picture waits, but where an IRAP picture drops
//! them.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_headers::hevc::{
    Dpb, MOST_SLOTS, NalHeader, Output, Picture, Pps, RefLists, SliceHeader, SliceType, Sps,
    nal_header, parse_picture, parse_sequence, parse_slice_header, parse_video, picture_ids,
    slice_pps_id, slot_count,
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
    let mut buffer = Buffer::default();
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
                if s.first_slice_segment_in_pic {
                    buffer.begin(sps, &s);
                }
                buffer.lists(&s);
                if !s.dependent_slice_segment {
                    independent = Some(s);
                }
            }
            NalHeader::EOS => {
                buffer.end();
                buffer.dpb.end_of_sequence();
            }
            _ => {}
        }
    }
    buffer.end();
    let flushed = buffer.dpb.flush();
    buffer.put_out(&flushed);
});

/// The decoded picture buffer, the picture begun, and the slots holding a picture not yet put
/// out.
#[derive(Default)]
struct Buffer {
    dpb: Dpb,
    current: Option<Picture>,
    waiting: [bool; MOST_SLOTS],
}

impl Buffer {
    fn begin(&mut self, sps: &Sps, slice: &SliceHeader) {
        self.end();
        let Ok(Some(picture)) = self.dpb.begin_picture(sps, slice) else { return };
        let quiet = slice.nal.is_cra() || slice.no_output_of_prior_pics;
        if picture.no_rasl_output && quiet {
            // What waited may have gone unseen; what it put out first was still waiting.
            for o in &picture.output {
                assert!(self.waiting[usize::from(o.slot)]);
            }
            self.waiting = [false; MOST_SLOTS];
        } else {
            self.put_out(&picture.output);
        }
        if picture.no_rasl_output {
            self.waiting = [false; MOST_SLOTS];
        }
        let slot = usize::from(picture.slot);
        assert!(slot < slot_count(sps));
        assert!(!self.waiting[slot], "a slot given out while its picture waits");
        for (i, r) in picture.references.iter().enumerate() {
            assert!(usize::from(r.slot) < MOST_SLOTS && r.slot != picture.slot);
            assert!(picture.references[..i].iter().all(|o| o.slot != r.slot));
        }
        self.waiting[slot] = picture.output_flag;
        self.current = Some(picture);
    }

    fn end(&mut self) {
        let Some(picture) = self.current.take() else { return };
        match self.dpb.end_picture() {
            Ok(output) => self.put_out(&output),
            Err(_) => self.waiting[usize::from(picture.slot)] = false,
        }
    }

    fn put_out(&mut self, output: &[Output]) {
        for o in output {
            let slot = usize::from(o.slot);
            assert!(slot < MOST_SLOTS && self.waiting[slot], "put out twice, or never begun");
            self.waiting[slot] = false;
        }
    }

    fn lists(&self, slice: &SliceHeader) {
        let Some(picture) = &self.current else { return };
        let Ok(RefLists { l0, l1 }) = self.dpb.lists(slice) else { return };
        let active = |minus1: u8, used: bool| if used { usize::from(minus1) + 1 } else { 0 };
        let inter = slice.slice_type != SliceType::I;
        assert_eq!(l0.len(), active(slice.num_ref_idx_l0_active_minus1, inter));
        assert_eq!(l1.len(), active(slice.num_ref_idx_l1_active_minus1, slice.slice_type == SliceType::B));
        for entry in l0.iter().chain(&l1).flatten() {
            assert!(picture.references.iter().any(|r| r.slot == entry.slot && r.long_term == entry.long_term));
        }
    }
}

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
