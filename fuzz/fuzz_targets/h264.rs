//! Reads any bytes as an H.264 stream's parameter sets, the way a decoder handing slices to a
//! GPU would: split into NAL units by start codes, sequence parameter sets kept by their IDs,
//! and each picture parameter set read with the sequence parameter set it names. Nothing panics,
//! and a sequence parameter set that reads describes a picture with some size within the limits.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_headers::h264::{Sps, parse_picture, parse_sequence, picture_ids};
use pieria_headers::nal::annex_b;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_elements: 1 << 16,
        ..Limits::default()
    };
    let mut sequences: Vec<Option<Sps>> = vec![None; 32];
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
                let Ok((_, sps_id)) = picture_ids(nal) else { continue };
                let Some(Some(sps)) = sequences.get(usize::from(sps_id)) else { continue };
                if let Ok(p) = parse_picture(nal, sps, &limits) {
                    let _ = p.scaling_lists(sps);
                }
            }
            _ => {}
        }
    }
});
