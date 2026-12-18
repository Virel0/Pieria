//! Reads any bytes as VP9 the way the GPU decoders do: chunks of the lengths their first two
//! bytes give (little endian), each a frame or a superframe, which `pieria_gpu`'s VP9 front end
//! turns into steps. Nothing panics; each frame decodes into a slot below 9 that no reference
//! slot holds, an inter frame's references are slots decoded into that its header's reference
//! slots hold, its bytes run past its headers; each slot put out was decoded into; the
//! quantizer and loop filter values of every segment are worked out; and each frame's VA-API
//! buffers and NVDEC layout build, naming the surface of every reference slot that holds a
//! frame and the whole frame's data, as do its Vulkan Video structures, naming its references'
//! slots and where its compressed header and tiles start. The first chunk is also
//! read alone, as a frame, by `pieria-headers`. A refusal stops the stream, as it stops a
//! decoder.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::vp9::{SLOTS, Stream, Vp9Step};
use pieria_headers::vp9::{self, MAX_SEGMENTS};

const SURFACES: [u32; 9] = [10, 11, 12, 13, 14, 15, 16, 17, 18];

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 24,
        ..Limits::default()
    };
    let chunks = chunks(data);
    if let Some(first) = chunks.first() {
        let _ = vp9::Stream::new().frame(first);
        let _ = vp9::frames(first);
    }
    let mut stream = Stream::new(&limits);
    let mut decoded = [false; SLOTS as usize];
    for chunk in &chunks {
        let mut steps = Vec::new();
        if stream.push(chunk, &mut steps).is_err() {
            return;
        }
        check(&steps, &mut decoded);
    }
});

/// `data` as chunks, each after its length in two bytes.
fn chunks(mut data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    while let Some((len, rest)) = data.split_first_chunk::<2>() {
        let (chunk, after) = rest.split_at(usize::from(u16::from_le_bytes(*len)).min(rest.len()));
        out.push(chunk);
        data = after;
    }
    out
}

fn check(steps: &[Vp9Step], decoded: &mut [bool; SLOTS as usize]) {
    for step in steps {
        match step {
            Step::Decode(job) => {
                assert!(job.slot < SLOTS);
                assert!(!job.pictures.contains(&Some(job.slot)));
                let h = &job.header;
                assert_eq!(job.names.is_none(), h.intra());
                for (name, idx) in job.names.iter().flatten().zip(h.ref_frame_idx) {
                    assert_eq!(job.pictures[usize::from(idx)], Some(*name));
                    assert!(decoded[usize::from(*name)]);
                }
                let headers = h.uncompressed_size as usize + usize::from(h.compressed_size);
                assert!(job.bitstream.len() > headers);
                assert!(h.tile_cols_log2 <= 6 && h.tile_rows_log2 <= 2);
                assert!(matches!(job.format.bit_depth, 8 | 10));
                for segment in 0..MAX_SEGMENTS {
                    let q = i32::from(vp9::segment_qindex(h, segment));
                    let depth = job.format.bit_depth;
                    assert!(vp9::dc_q(depth, q + i32::from(h.quantization.delta_q_y_dc)).is_some());
                    assert!(vp9::ac_q(depth, q).is_some());
                    let levels = vp9::filter_levels(h, segment);
                    assert!(levels.iter().flatten().all(|&l| l <= 63));
                }
                // VA-API's sizes are 16 bits: a frame 65,536 samples wide or high is refused.
                let named = pieria_vaapi::fuzzing::vp9(job, &SURFACES);
                assert_eq!(named.is_ok(), h.size.iter().all(|&s| s <= 0xFFFF));
                if let Ok(named) = named {
                    for (surface, picture) in named.references.iter().zip(job.pictures) {
                        let want = picture.map_or(u32::MAX, |s| SURFACES[usize::from(s)]);
                        assert_eq!(*surface, want);
                    }
                    assert_eq!(named.sizes.0 as usize, job.bitstream.len());
                    assert_eq!(named.sizes.1, h.uncompressed_size);
                }
                pieria_nvenc::nvdec::check_vp9(job).unwrap();
                let (offsets, names) = pieria_gpu::check_vulkan_vp9(job).unwrap();
                assert_eq!(offsets[0], h.uncompressed_size);
                assert_eq!(offsets[1] as usize, headers);
                assert_eq!(names, job.names.map_or([-1; 3], |n| n.map(i32::from)));
                decoded[usize::from(job.slot)] = true;
            }
            Step::Conceal { .. } => panic!("VP9 conceals nothing"),
            Step::Output { slot, .. } => assert!(decoded[usize::from(*slot)]),
        }
    }
}
