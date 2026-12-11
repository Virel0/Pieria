//! Reads any bytes as a Dolby Vision RPU, both as they are and with their CRC made to match (so
//! the reader goes past its check), with and without earlier sequence information; rewrites
//! each as a NAL unit for profile 8.1. Nothing panics or allocates more than the data could
//! hold, an RPU that reads writes back to bytes that read as the same RPU, and a rewritten RPU
//! reads, with its residual off. Each RPU that reads also goes through profile 5's composer and
//! conversion on a small picture made of the same bytes: whatever it refuses, nothing panics,
//! and what it makes are 10-bit codes of the picture's size.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_dolby_vision::{Picture, Rpus, compose, to_hdr10};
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

/// `rpu` through profile 5's composer and conversion, on a 5 x 3 picture of `data`'s bytes.
fn profile_5(rpu: &Rpu, data: &[u8]) {
    let Ok(step) = Rpus::new().take(rpu) else {
        return;
    };
    let mut bytes = data.iter().cycle().copied();
    let mut plane = |n: usize| -> Vec<u16> {
        (0..n)
            .map(|_| u16::from_le_bytes([bytes.next().unwrap_or(0), bytes.next().unwrap_or(0)]))
            .collect()
    };
    let bl = Picture {
        size: [5, 3],
        planes: [plane(15), plane(6), plane(6)],
    };
    let limits = Limits::default();
    let ipt = compose(&step.composer, &bl, &limits).unwrap();
    let top = (1u16 << step.composer.hdr_bit_depth()) - 1;
    assert!(ipt.planes.iter().flatten().all(|&v| v <= top));
    let hdr = to_hdr10(&step.conversion, &ipt, &limits).unwrap();
    assert_eq!(hdr.planes.each_ref().map(Vec::len), [15, 6, 6]);
    assert!(hdr.planes.iter().flatten().all(|&v| v <= 1023));
    assert!(step.mastering.peak.is_finite() && step.mastering.black.is_finite());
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
            let mut with_sequence = rpu.clone();
            with_sequence.sequence = rpu.sequence.or(before.copied());
            profile_5(&with_sequence, data);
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
