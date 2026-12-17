use std::path::PathBuf;

use pieria_gpu::decode::Step;

use super::*;

/// The frames to decode of a VP9 stream of `pieria-headers`' tests.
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
fn names_the_references_surfaces_and_the_headers_lengths() {
    let jobs = jobs("altref");
    for job in &jobs {
        let p = picture(job).unwrap();
        let v = &p.vp9;
        let h = &job.header;
        if let Some(names) = job.names {
            assert_eq!([v.last_ref_idx, v.golden_ref_idx, v.alt_ref_idx], names);
            assert_eq!(v.active_ref_idx, names.map(u32::from));
        }
        assert_eq!(v.frame_tag_size, h.uncompressed_size);
        assert_eq!(v.offset_to_dct_parts, u32::from(h.compressed_size));
        assert_eq!([v.width, v.height], h.size);
        assert_eq!(p.macroblocks, [8, 6]);
        assert_eq!(
            (p.intra, p.reference),
            (h.intra(), h.refresh_frame_flags != 0)
        );
        // frameType is bit 5, showFrame bit 6, refreshEntropyProbs bit 13.
        assert_eq!((v.frame_bits >> 5) & 1, u16::from(!h.key_frame));
        assert_eq!((v.frame_bits >> 6) & 1, u16::from(h.show_frame));
        assert_eq!((v.frame_bits >> 13) & 1, u16::from(h.refresh_frame_context));
        assert_eq!(v.qp_y_ac, i32::from(h.quantization.base_q_idx));
        assert_eq!(v.mcomp_filter_type, u32::from(h.interpolation_filter));
    }
}

#[test]
fn hands_on_signed_deltas_as_their_twos_complement() {
    let job = &jobs("segments")[0];
    let v = picture(job).unwrap().vp9;
    assert_eq!(v.mb_ref_lf_delta, [1, 0, u32::MAX, u32::MAX]);
    assert_eq!(v.segment_bits & 1, 1);
    let negative = job.header.segmentation.feature_data[0][0];
    assert!(negative < 0);
    assert_eq!(v.segment_feature_data[0][0], negative);
}

#[test]
fn gives_profile_2_its_bit_depth() {
    let v = picture(&jobs("ten-bit")[0]).unwrap().vp9;
    assert_eq!(v.frame_bits & 7, 2);
    assert_eq!((v.bit_depth_minus8_luma, v.bit_depth_minus8_chroma), (2, 2));
}

#[test]
fn refuses_surfaces_past_the_decoders() {
    let jobs = jobs("altref");
    let mut inter = jobs.iter().find(|j| j.names.is_some()).unwrap().clone();
    inter.names = Some([0, 1, SLOTS]);
    assert!(picture(&inter).is_err());
    let mut own = jobs[1].clone();
    if let Some(names) = own.names.as_mut() {
        names[0] = own.slot;
        assert!(picture(&own).is_err());
    }
}

#[test]
fn hands_on_each_quantizer_delta_and_the_feature_mode_in_place() {
    let mut job = jobs("odd").remove(1);
    let q = &mut job.header.quantization;
    (
        q.base_q_idx,
        q.delta_q_y_dc,
        q.delta_q_uv_dc,
        q.delta_q_uv_ac,
    ) = (100, -3, 5, -7);
    job.header.segmentation.enabled = true;
    job.header.segmentation.abs_or_delta_update = true;
    let v = picture(&job).unwrap().vp9;
    assert_eq!(
        (v.qp_y_ac, v.qp_y_dc, v.qp_ch_dc, v.qp_ch_ac),
        (100, -3, 5, -7)
    );
    // segmentEnabled bit 0, segmentFeatureMode bit 3.
    assert_eq!(v.segment_bits, 0b1001);
    job.header.segmentation.abs_or_delta_update = false;
    assert_eq!(picture(&job).unwrap().vp9.segment_bits, 0b0001);
}

#[test]
fn a_decoder_takes_only_frames_of_its_size_bit_depth_and_profile() {
    let eight = jobs("odd").remove(0);
    let ten = jobs("ten-bit").remove(0);
    let (size, format) = (eight.header.size, eight.format);
    assert!(fits(size, &format, &eight));
    // A 10-bit profile 2 frame of the same size.
    let mut same_size = ten.clone();
    same_size.header.size = size;
    assert!(!fits(size, &format, &same_size));
    let mut other_profile = eight.clone();
    other_profile.format.profile_idc = 2;
    assert!(!fits(size, &format, &other_profile));
    let mut larger = eight.clone();
    larger.header.size = [64, 64];
    assert!(!fits(size, &format, &larger));
    assert!(ten.header.key_frame && eight.header.key_frame);
}

#[test]
fn a_key_frame_of_another_format_replaces_the_decoder_and_an_inter_frame_doesnt() {
    let eight = jobs("odd");
    let ten = jobs("ten-bit");
    let (key, inter) = (&eight[0], &eight[1]);
    let open = Some((key.header.size, &key.format));
    // Another bit depth, profile and size: a key frame takes over, an inter frame can't.
    assert!(reopens(open, &ten[0]));
    let mut ten_inter = ten[1].clone();
    assert!(!ten_inter.header.key_frame);
    assert!(!reopens(open, &ten_inter));
    // The same format: kept; and nothing open: nothing to replace.
    assert!(!reopens(open, key) && !reopens(open, inter));
    assert!(!reopens(None, &ten[0]));
    ten_inter.header.size = key.header.size;
    assert!(!reopens(open, &ten_inter));
}

#[test]
fn gives_the_frame_context_a_frame_decodes_with_not_the_coded_one() {
    let mut intra = jobs("odd").remove(0);
    // An intra frame coded with context 2 decodes with context 0 (6.2).
    intra.header.coded_frame_context_idx = 2;
    intra.header.frame_context_idx = 0;
    assert_eq!((picture(&intra).unwrap().vp9.frame_bits >> 3) & 3, 0);
    let mut inter = jobs("odd").remove(1);
    (
        inter.header.coded_frame_context_idx,
        inter.header.frame_context_idx,
    ) = (3, 3);
    assert_eq!((picture(&inter).unwrap().vp9.frame_bits >> 3) & 3, 3);
}
