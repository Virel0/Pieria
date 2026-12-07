//! Reads any bytes as HE-AACv2's parametric stereo data, frame after frame with the reader's
//! state carried: each frame is cut off by a length byte and given a bit length and a first bit
//! from two more. Nothing panics, a frame read never takes more bits than it was given, and
//! every value the rows hold within its bands stays in the range the reader enforces.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_aac::ps::{MAX_CODED, MAX_ENVELOPES, Reader};

fuzz_target!(|data: &[u8]| {
    let mut reader = Reader::new();
    let mut data = data;
    for _ in 0..64 {
        let Some((&[size, start, cut], rest)) = data.split_first_chunk::<3>() else {
            return;
        };
        let len = usize::from(size).min(rest.len());
        let (frame, rest) = rest.split_at(len);
        data = rest;
        let start = usize::from(start % 8);
        let bits = (8 * len).saturating_sub(start + usize::from(cut % 8));
        let Ok(f) = reader.read(frame, start, bits) else {
            continue;
        };
        assert!(f.bits <= bits);
        assert!(f.envelopes <= MAX_CODED && f.held() <= MAX_ENVELOPES);
        let iid = if f.fine() { 15 } else { 7 };
        for row in &f.values[..f.held()] {
            if f.header.iid.is_some() {
                assert!(row.iid[..f.iid_bands()].iter().all(|v| v.abs() <= iid));
            }
            assert!(row.icc[..f.icc_bands()].iter().all(|v| (0..=7).contains(v)));
            assert!(row.ipd.iter().chain(&row.opd).all(|v| (0..=7).contains(v)));
        }
    }
});
