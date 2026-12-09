//! Reads any bytes as an H.264 stream the way a decoder handing slices to a GPU would: split
//! into NAL units by start codes, sequence and picture parameter sets kept by their IDs, each
//! slice header read with the parameter sets it names, each picture's order counts worked out,
//! and each picture taken through the decoded picture buffer, with every slice's reference
//! lists. Nothing panics; a sequence parameter set that reads describes a picture with some size
//! within the limits, and a slice header's data starts inside its NAL unit, at an offset that
//! fits the 16 bits VA-API gives it. The buffer gives slots below the sequence's slot count, at
//! most 16 references, and lists as long as the slice's active references naming only stored
//! references; it puts out only pictures begun, each once, never handing on a slot whose
//! picture waits, but where an IDR picture drops them (`no_output_of_prior_pics_flag`, or a
//! new picture or buffer size).

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_headers::h264::{
    Dpb, MOST_SLOTS, Output, PicOrderCntState, Picture, Pps, RefLists, RefPicMarking, SliceHeader,
    SliceKind, Sps, dpb_frames, parse_picture, parse_sequence, parse_slice_header, picture_ids,
    slice_pps_id, slot_count,
};
use pieria_headers::nal::annex_b;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_elements: 1 << 16,
        ..Limits::default()
    };
    let mut sequences: Vec<Option<Sps>> = vec![None; 32];
    let mut pictures: Vec<Option<Pps>> = vec![None; 256];
    let mut counts = PicOrderCntState::new();
    let mut buffer = Buffer::default();
    for nal in annex_b(data) {
        match nal.first().map(|b| b & 0x1F) {
            Some(7) => {
                let Ok(s) = parse_sequence(nal, &limits) else { continue };
                let (width, height) = s.cropped_size();
                assert!(width > 0 && height > 0);
                let frame = u64::from(s.width_in_mbs()) * u64::from(s.frame_height_in_mbs());
                assert!(frame <= limits.max_elements);
                let id = usize::from(s.seq_parameter_set_id);
                if let Some(slot) = sequences.get_mut(id) {
                    *slot = Some(s);
                }
            }
            Some(8) => {
                let Ok((id, sps_id)) = picture_ids(nal) else { continue };
                let Some(Some(sps)) = sequences.get(usize::from(sps_id)) else { continue };
                let Ok(p) = parse_picture(nal, sps, &limits) else { continue };
                let _ = p.scaling_lists(sps);
                if let Some(slot) = pictures.get_mut(usize::from(id)) {
                    *slot = Some(p);
                }
            }
            Some(1 | 5) => {
                let Ok(id) = slice_pps_id(nal) else { continue };
                let Some(Some(pps)) = pictures.get(usize::from(id)) else { continue };
                let Some(Some(sps)) = sequences.get(usize::from(pps.seq_parameter_set_id)) else {
                    continue;
                };
                // The picture parameter set was read with the sequence parameter set then
                // under its ID; a later one may differ, which the slice must survive too.
                let Ok(s) = parse_slice_header(nal, sps, pps, &limits) else { continue };
                let bits = u64::try_from(nal.len()).unwrap() * 8;
                assert!(s.header_bits <= bits && s.header_bits < 1 << 16);
                assert!(s.modifications_l0.len() <= 32 && s.modifications_l1.len() <= 32);
                if s.first_mb_in_slice == 0 {
                    let _ = counts.next(sps, &s).map(|c| (c.picture(), c.after_reset()));
                    buffer.begin(sps, &s);
                }
                buffer.lists(&s);
            }
            _ => {}
        }
    }
    buffer.end();
    let flushed = buffer.dpb.flush();
    buffer.put_out(&flushed);
});

/// The decoded picture buffer, the picture begun, the slots holding a picture not yet put out,
/// and the last picture's buffer and picture sizes.
#[derive(Default)]
struct Buffer {
    dpb: Dpb,
    current: Option<Picture>,
    waiting: [bool; MOST_SLOTS],
    sizes: Option<(usize, u32, u32)>,
}

impl Buffer {
    fn begin(&mut self, sps: &Sps, slice: &SliceHeader) {
        self.end();
        let Ok(picture) = self.dpb.begin_picture(sps, slice) else { return };
        self.put_out(&picture.output);
        let sizes = (dpb_frames(sps), sps.width_in_mbs(), sps.frame_height_in_mbs());
        let quiet = matches!(
            slice.dec_ref_pic_marking,
            Some(RefPicMarking::Idr { no_output_of_prior_pics: true, .. })
        );
        if slice.idr && (quiet || self.sizes.is_some_and(|s| s != sizes)) {
            self.waiting = [false; MOST_SLOTS];
        }
        self.sizes = Some(sizes);
        let slot = usize::from(picture.slot);
        assert!(slot < slot_count(sps) && slot_count(sps) <= MOST_SLOTS);
        assert!(picture.references.len() <= 16);
        for (i, r) in picture.references.iter().enumerate() {
            assert!(usize::from(r.slot) < MOST_SLOTS && (r.top.is_some() || r.bottom.is_some()));
            assert!(picture.references[..i].iter().all(|o| o.slot != r.slot));
            assert!(r.slot != picture.slot || picture.second_field);
        }
        if picture.second_field {
            assert!(self.waiting[slot] || picture.references.iter().any(|r| r.slot == picture.slot));
        } else {
            assert!(!self.waiting[slot], "a slot given out while its picture waits");
            self.waiting[slot] = true;
        }
        self.current = Some(picture);
    }

    fn end(&mut self) {
        let Some(picture) = self.current.take() else { return };
        match self.dpb.end_picture() {
            Ok(output) => self.put_out(&output),
            Err(_) if !picture.second_field => self.waiting[usize::from(picture.slot)] = false,
            Err(_) => {}
        }
    }

    fn put_out(&mut self, output: &[Output]) {
        for o in output {
            let slot = usize::from(o.slot);
            assert!(slot < MOST_SLOTS && self.waiting[slot], "put out twice, or never begun");
            assert!(o.order.top.is_some() || o.order.bottom.is_some());
            self.waiting[slot] = false;
        }
    }

    fn lists(&self, slice: &SliceHeader) {
        let Some(picture) = &self.current else { return };
        let Ok(RefLists { l0, l1 }) = self.dpb.lists(slice) else { return };
        let active = |minus1: u8, used: bool| if used { usize::from(minus1) + 1 } else { 0 };
        let kind = slice.kind();
        let inter = matches!(kind, SliceKind::P | SliceKind::Sp | SliceKind::B);
        assert_eq!(l0.len(), active(slice.num_ref_idx_l0_active_minus1, inter));
        assert_eq!(l1.len(), active(slice.num_ref_idx_l1_active_minus1, kind == SliceKind::B));
        for entry in l0.iter().chain(&l1).flatten() {
            assert!(picture.references.iter().any(|r| r.slot == entry.slot));
        }
    }
}
