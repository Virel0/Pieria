use std::path::PathBuf;

use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::vp9::{Job, Stream};

use super::*;

const SURFACES: [u32; 9] = [20, 21, 22, 23, 24, 25, 26, 27, 28];

/// The jobs of a VP9 stream of `pieria-headers`' tests, in decoding order.
fn jobs(name: &str) -> Vec<Job> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/vp9")
        .join(format!("{name}.ivf"));
    let data = std::fs::read(path).unwrap();
    let mut at = usize::from(u16::from_le_bytes([data[6], data[7]]));
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    while at + 12 <= data.len() {
        let size = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        stream
            .push(&data[at + 12..at + 12 + size], &mut steps)
            .unwrap();
        at += 12 + size;
    }
    steps
        .into_iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(*job),
            _ => None,
        })
        .collect()
}

#[test]
fn names_each_reference_slots_surface_and_the_references_by_slot() {
    let jobs = jobs("altref");
    for job in &jobs {
        let b = buffers(job, &SURFACES).unwrap();
        for (i, picture) in job.pictures.iter().enumerate() {
            let want = picture.map_or(INVALID_ID, |s| SURFACES[usize::from(s)]);
            assert_eq!(b.picture.reference_frames[i], want);
        }
        let f = b.picture.pic_fields;
        let idx = [(f >> 19) & 7, (f >> 23) & 7, (f >> 27) & 7];
        if !job.header.intra() {
            assert_eq!(idx, job.header.ref_frame_idx.map(u32::from));
            assert_eq!(
                [(f >> 22) & 1, (f >> 26) & 1, (f >> 30) & 1],
                [1, 2, 3].map(|i| u32::from(job.header.ref_frame_sign_bias[i]))
            );
        }
        assert_eq!((f >> 2) & 1, u32::from(!job.header.key_frame));
        assert_eq!((f >> 3) & 1, u32::from(job.header.show_frame));
        assert_eq!((f >> 7) & 7, u32::from(job.header.interpolation_filter));
        assert_eq!((f >> 14) & 3, u32::from(job.header.frame_context_idx));
    }
    assert!(
        jobs.iter()
            .any(|j| !j.header.intra() && j.pictures.iter().all(Option::is_some))
    );
}

#[test]
fn gives_the_frames_sizes_and_headers_lengths() {
    let job = &jobs("odd")[0];
    let b = buffers(job, &SURFACES).unwrap();
    let p = &b.picture;
    assert_eq!((p.frame_width, p.frame_height), (33, 17));
    assert_eq!(
        u32::from(p.frame_header_length_in_bytes),
        job.header.uncompressed_size
    );
    assert_eq!(p.first_partition_size, job.header.compressed_size);
    assert_eq!(b.slice.slice_data_size as usize, job.bitstream.len());
    assert_eq!((b.slice.slice_data_offset, b.slice.slice_data_flag), (0, 0));
    assert_eq!((p.profile, p.bit_depth), (0, 8));
    // Subsampling 4:2:0, a key frame shown.
    assert_eq!(p.pic_fields & 0xF, 0b1011);
    let ten = &jobs("ten-bit")[0];
    let b = buffers(ten, &SURFACES).unwrap();
    assert_eq!((b.picture.profile, b.picture.bit_depth), (2, 10));
}

#[test]
fn gives_each_segments_quantizers_and_filter_levels() {
    for job in jobs("segments") {
        let h = &job.header;
        let b = buffers(&job, &SURFACES).unwrap();
        let depth = h.color.bit_depth;
        for (s, p) in b.slice.seg_param.iter().enumerate() {
            if !h.segmentation.enabled && s > 0 {
                assert_eq!(*p, SegmentParameter::default());
                continue;
            }
            let q = i32::from(segment_qindex(h, s));
            assert_eq!(p.luma_ac_quant_scale as u16, ac_q(depth, q).unwrap());
            assert_eq!(p.chroma_ac_quant_scale as u16, ac_q(depth, q).unwrap());
            assert_eq!(p.luma_dc_quant_scale as u16, dc_q(depth, q).unwrap());
            assert_eq!(p.filter_level, filter_levels(h, s));
        }
        assert_eq!(b.picture.mb_segment_tree_probs, h.segmentation.tree_probs);
    }
    let lossless = &jobs("lossless")[0];
    let b = buffers(lossless, &SURFACES).unwrap();
    assert_eq!(b.picture.pic_fields >> 31, 1);
    assert_eq!(b.slice.seg_param[0].luma_ac_quant_scale, 4);
}

#[test]
fn packs_segment_features_as_the_header_lays_them_out() {
    let mut job = jobs("odd").remove(0);
    let seg = &mut job.header.segmentation;
    seg.enabled = true;
    seg.feature_enabled[2][SEG_LVL_REF_FRAME] = true;
    seg.feature_data[2][SEG_LVL_REF_FRAME] = 3;
    seg.feature_enabled[5][SEG_LVL_SKIP] = true;
    let b = buffers(&job, &SURFACES).unwrap();
    assert_eq!(b.slice.seg_param[2].segment_flags, 0b0111);
    assert_eq!(b.slice.seg_param[5].segment_flags, 0b1000);
    assert_eq!(b.slice.seg_param[0].segment_flags, 0);
}

#[test]
fn refuses_slots_without_surfaces() {
    let jobs = jobs("altref");
    let inter = jobs.iter().find(|j| !j.header.intra()).unwrap();
    assert!(buffers(inter, &SURFACES[..1]).is_err());
    let mut lost = inter.clone();
    let idx = usize::from(lost.header.ref_frame_idx[0]);
    lost.pictures[idx] = None;
    assert!(buffers(&lost, &SURFACES).is_err());
}
