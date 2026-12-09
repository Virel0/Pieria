//! Reads any bytes as an H.264 stream the way a decoder handing slices to a GPU would: split
//! into NAL units by start codes, sequence and picture parameter sets kept by their IDs, each
//! slice header read with the parameter sets it names, and each picture's order counts worked
//! out. Nothing panics; a sequence parameter set that reads describes a picture with some size
//! within the limits, and a slice header's data starts inside its NAL unit, at an offset that
//! fits the 16 bits VA-API gives it.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_headers::h264::{
    PicOrderCntState, Pps, Sps, parse_picture, parse_sequence, parse_slice_header, picture_ids,
    slice_pps_id,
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
                }
            }
            _ => {}
        }
    }
});
