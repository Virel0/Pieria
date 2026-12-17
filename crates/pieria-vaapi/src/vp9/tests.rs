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

#[test]
fn packs_each_flag_at_its_place() {
    let base = jobs("odd").remove(1);
    let fields = |job: &Job| buffers(job, &SURFACES).unwrap().picture.pic_fields;
    // Each flag set alone on an inter frame with every other flag clear.
    let mut clear = base.clone();
    let h = &mut clear.header;
    h.error_resilient_mode = false;
    h.intra_only = false;
    h.allow_high_precision_mv = false;
    h.frame_parallel_decoding_mode = false;
    h.reset_frame_context = 0;
    h.refresh_frame_context = false;
    h.segmentation.enabled = false;
    h.segmentation.temporal_update = false;
    h.segmentation.update_map = false;
    let zero = fields(&clear);
    type Set = fn(&mut pieria_headers::vp9::FrameHeader);
    let cases: [(Set, u32); 9] = [
        (|h| h.error_resilient_mode = true, 1 << 4),
        (|h| h.intra_only = true, 1 << 5),
        (|h| h.allow_high_precision_mv = true, 1 << 6),
        (|h| h.frame_parallel_decoding_mode = true, 1 << 10),
        (|h| h.reset_frame_context = 3, 3 << 11),
        (|h| h.refresh_frame_context = true, 1 << 13),
        (|h| h.segmentation.enabled = true, 1 << 16),
        (|h| h.segmentation.temporal_update = true, 1 << 17),
        (|h| h.segmentation.update_map = true, 1 << 18),
    ];
    for (set, bit) in cases {
        let mut job = clear.clone();
        set(&mut job.header);
        assert_eq!(fields(&job) ^ zero, bit, "{bit:#x}");
    }
}

#[test]
fn builds_each_quantizer_from_its_own_delta() {
    let mut job = jobs("odd").remove(1);
    let q = &mut job.header.quantization;
    q.base_q_idx = 100;
    (q.delta_q_y_dc, q.delta_q_uv_dc, q.delta_q_uv_ac) = (-3, 5, -7);
    let s = buffers(&job, &SURFACES).unwrap().slice.seg_param[0];
    let (dc, ac) = (
        |b| dc_q(8, b).unwrap() as i16,
        |b| ac_q(8, b).unwrap() as i16,
    );
    assert_eq!(s.luma_ac_quant_scale, ac(100));
    assert_eq!(s.luma_dc_quant_scale, dc(97));
    assert_eq!(s.chroma_dc_quant_scale, dc(105));
    assert_eq!(s.chroma_ac_quant_scale, ac(93));
    // Distinct values, so a delta used in the wrong place shows.
    assert!(dc(97) != dc(105) && ac(93) != ac(100) && dc(105) != ac(93));
}

#[test]
fn a_session_takes_only_its_profile_and_a_key_frame_may_replace_it() {
    use crate::decoder::{Picture, fits};
    let eight = jobs("odd").remove(0);
    let ten = jobs("ten-bit").remove(0);
    let session = eight.format;
    assert!(fits(&session, &eight.format, Job::fixed_profile()));
    let mut profile_2 = eight.format;
    profile_2.profile_idc = 2;
    assert!(!fits(&session, &profile_2, Job::fixed_profile()));
    assert!(!fits(&session, &ten.format, Job::fixed_profile()));
    let all = jobs("altref");
    assert!(all[0].restarts());
    assert!(all.iter().skip(1).all(|j| !j.restarts()));
}

#[test]
fn gives_the_frame_context_a_frame_decodes_with_not_the_coded_one() {
    let context = |job: &Job| (buffers(job, &SURFACES).unwrap().picture.pic_fields >> 14) & 3;
    let mut intra = jobs("odd").remove(0);
    // An intra frame coded with context 2 decodes with context 0 (6.2).
    intra.header.coded_frame_context_idx = 2;
    intra.header.frame_context_idx = 0;
    assert_eq!(context(&intra), 0);
    let mut inter = jobs("odd").remove(1);
    (
        inter.header.coded_frame_context_idx,
        inter.header.frame_context_idx,
    ) = (3, 3);
    assert_eq!(context(&inter), 3);
}
