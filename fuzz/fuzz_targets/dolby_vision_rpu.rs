//! Reads any bytes as a Dolby Vision RPU, both as they are and with their CRC made to match (so
//! the reader goes past its check), with and without earlier sequence information; rewrites
//! each as a NAL unit for profile 8.1. Nothing panics or allocates more than the data could
//! hold, an RPU that reads writes back to bytes that read as the same RPU, and a rewritten RPU
//! reads, with its residual off.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_headers::dolby_vision::rpu::{Prediction, Rpu, Sequence, To81};
use pieria_headers::nal;

fn earlier() -> Sequence {
    Sequence {
        chroma_resampling_explicit_filter: false,
        coefficient_data_type: 0,
        coefficient_log2_denom: 23,
        vdr_rpu_normalized_idc: 1,
        bl_video_full_range: false,
        bl_bit_depth_minus8: 2,
        el_bit_depth_minus8: 2,
        vdr_bit_depth_minus8: 4,
        spatial_resampling_filter: false,
        reserved_zero_3bits: 0,
        el_spatial_resampling_filter: true,
        disable_residual: false,
    }
}

fuzz_target!(|data: &[u8]| {
    let mut fixed = vec![0x19];
    fixed.extend_from_slice(data);
    fixed.extend_from_slice(&pieria_bits::crc32_mpeg2(data).to_be_bytes());
    fixed.push(0x80);
    let seq = earlier();
    for rbsp in [data, &fixed[..]] {
        for before in [None, Some(&seq)] {
            let Ok(rpu) = Rpu::parse(rbsp, before) else {
                continue;
            };
            let written = rpu.write(before).unwrap();
            assert_eq!(Rpu::parse(&written, before).unwrap(), rpu);
        }
        let mut unit = vec![0x7C, 0x01];
        unit.extend_from_slice(&nal::emulation_prevented(rbsp));
        let mut to81 = To81::new();
        if let Ok(out) = to81.nal(&unit) {
            let read = Rpu::parse(&nal::rbsp(&out[2..]), None).unwrap();
            let seq = read.sequence.unwrap();
            assert!(seq.disable_residual && !seq.el_spatial_resampling_filter);
            if let Prediction::Sent(frame) = &read.prediction {
                assert!(frame.nlq.is_none() && frame.nlq_header.is_none());
            }
        }
    }
});
