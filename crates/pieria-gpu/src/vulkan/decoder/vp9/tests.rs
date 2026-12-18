use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::vp9::FrameHeader;

use super::ffi::{loop_filter_flags, picture_flags, segmentation_flags};
use super::header::{mask, std_picture};
use super::*;
use crate::decode::Codec;
use crate::vulkan::decoder::probe::{Answer, fit};
use crate::vulkan::decoder::profile::Profile;

/// The chunks of a VP9 stream of `pieria-headers`' tests, as IVF stores them.
fn chunks(name: &str) -> Vec<Vec<u8>> {
    ivf_chunks(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../pieria-headers/tests/files/vp9")
            .join(format!("{name}.ivf")),
    )
}

/// The chunks of the IVF file at `path`, each a frame or a superframe.
fn ivf_chunks(path: &std::path::Path) -> Vec<Vec<u8>> {
    let data = std::fs::read(path).unwrap();
    let mut at = usize::from(u16::from_le_bytes([data[6], data[7]]));
    let mut out = Vec::new();
    while at + 12 <= data.len() {
        let size = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        out.push(data[at + 12..at + 12 + size].to_vec());
        at += 12 + size;
    }
    out
}

/// Every job of a stream, through the Vulkan decoder's front end.
fn jobs(name: &str) -> Vec<Vp9Job> {
    let mut front = <Front as FrontEnd>::new(&Limits::default());
    let mut steps = Vec::new();
    for chunk in chunks(name) {
        front.push(&chunk, &mut steps).unwrap();
    }
    steps
        .into_iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(*job),
            _ => None,
        })
        .collect()
}

fn header(name: &str, index: usize) -> FrameHeader {
    jobs(name).swap_remove(index).job.header
}

/// 7.2.6: the motion vectors of the frame decoded before are used only after a shown frame of
/// the same size, by an inter frame that isn't error resilient.
#[test]
fn uses_the_previous_frames_motion_vectors_as_7_2_6_says() {
    let mut h = header("altref", 1);
    assert!(!h.intra() && !h.error_resilient_mode);
    let size = h.size;
    assert!(uses_prev_frame_mvs(Some((size, true)), &h));
    assert!(!uses_prev_frame_mvs(None, &h));
    assert!(!uses_prev_frame_mvs(Some((size, false)), &h));
    assert!(!uses_prev_frame_mvs(
        Some(([size[0] + 8, size[1]], true)),
        &h
    ));
    h.error_resilient_mode = true;
    assert!(!uses_prev_frame_mvs(Some((size, true)), &h));
    h.error_resilient_mode = false;
    h.intra_only = true;
    assert!(!uses_prev_frame_mvs(Some((size, true)), &h));
    let key = header("altref", 0);
    assert!(!uses_prev_frame_mvs(Some((key.size, true)), &key));
}

/// Through a stream with hidden frames, each job's flag follows the frame decoded before it:
/// never after a hidden one, and never for a key frame.
#[test]
fn marks_each_job_after_the_frame_decoded_before() {
    let jobs = jobs("altref");
    assert!(jobs.iter().any(|j| !j.job.header.show_frame));
    let mut last = None;
    for j in &jobs {
        let h = &j.job.header;
        let shown_before = last.is_some_and(|(_, shown)| shown);
        assert_eq!(j.use_prev_frame_mvs, uses_prev_frame_mvs(last, h));
        if j.use_prev_frame_mvs {
            assert!(shown_before && !h.intra());
        }
        last = Some((h.size, h.show_frame));
    }
    assert!(jobs.iter().any(|j| j.use_prev_frame_mvs));
    assert!(!jobs[0].use_prev_frame_mvs);
    let resilient = self::jobs("resilient");
    assert!(resilient.iter().all(|j| !j.use_prev_frame_mvs));
}

#[test]
fn packs_flags_into_masks() {
    assert_eq!(mask(&[true, false, true]), 0b101);
    assert_eq!(mask(&[false; 4]), 0);
    assert_eq!(mask(&[true; 8]), 0xFF);
}

/// The picture's structure points at its colour, loop filter and segmentation structures, and
/// gives the uncompressed header's values as coded.
#[test]
fn describes_frame_headers() {
    for j in jobs("altref") {
        let h = &j.job.header;
        let p = std_picture(h, j.use_prev_frame_mvs);
        assert!(std::ptr::eq(p.info.p_color_config, &p.color));
        assert!(std::ptr::eq(p.info.p_loop_filter, &p.loop_filter));
        assert!(std::ptr::eq(p.info.p_segmentation, &p.segmentation));
        let i = &p.info;
        assert_eq!(i.frame_type, u32::from(!h.key_frame));
        assert_eq!(i.profile, 0);
        assert_eq!(i.flags & picture_flags::SHOW_FRAME != 0, h.show_frame);
        assert_eq!(
            i.flags & picture_flags::USE_PREV_FRAME_MVS != 0,
            j.use_prev_frame_mvs
        );
        assert_eq!(
            i.flags & picture_flags::REFRESH_FRAME_CONTEXT != 0,
            h.refresh_frame_context
        );
        assert_eq!(i.refresh_frame_flags, h.refresh_frame_flags);
        assert_eq!(i.frame_context_idx, h.frame_context_idx);
        assert_eq!(i.interpolation_filter, u32::from(h.interpolation_filter));
        assert_eq!(i.base_q_idx, h.quantization.base_q_idx);
        assert_eq!(i.ref_frame_sign_bias_mask & 1, 0);
        for (bit, &bias) in h.ref_frame_sign_bias.iter().enumerate() {
            assert_eq!(i.ref_frame_sign_bias_mask >> bit & 1 == 1, bias);
        }
        assert_eq!((p.color.bit_depth, p.color.subsampling_x), (8, 1));
        assert_eq!(p.loop_filter.loop_filter_level, h.loop_filter.level);
        assert_eq!(
            p.loop_filter.loop_filter_ref_deltas,
            h.loop_filter.ref_deltas
        );
    }
    // The altref stream's hidden frames are predicted from with the opposite sign.
    assert!(jobs("altref").iter().any(|j| {
        let p = std_picture(&j.job.header, false);
        p.info.ref_frame_sign_bias_mask == 0b1000
    }));
    let ten = jobs("ten-bit");
    let p = std_picture(&ten[0].job.header, false);
    assert_eq!((p.info.profile, p.color.bit_depth), (2, 10));
}

/// Where a frame updates loop filter deltas, every delta is marked as updated, to the value in
/// force; otherwise none is.
#[test]
fn marks_every_loop_filter_delta_updated_with_the_values_in_force() {
    let mut h = header("altref", 0);
    h.loop_filter.delta_enabled = true;
    h.loop_filter.delta_update = true;
    h.loop_filter.ref_deltas = [1, 0, -1, -1];
    h.loop_filter.mode_deltas = [0, 2];
    let p = std_picture(&h, false);
    let l = &p.loop_filter;
    assert_eq!(
        l.flags,
        loop_filter_flags::DELTA_ENABLED | loop_filter_flags::DELTA_UPDATE
    );
    assert_eq!((l.update_ref_delta, l.update_mode_delta), (0x0F, 0x03));
    assert_eq!(l.loop_filter_ref_deltas, [1, 0, -1, -1]);
    assert_eq!(l.loop_filter_mode_deltas, [0, 2]);
    h.loop_filter.delta_update = false;
    let p = std_picture(&h, false);
    assert_eq!(p.loop_filter.flags, loop_filter_flags::DELTA_ENABLED);
    assert_eq!(
        (
            p.loop_filter.update_ref_delta,
            p.loop_filter.update_mode_delta
        ),
        (0, 0)
    );
    assert_eq!(p.loop_filter.loop_filter_ref_deltas, [1, 0, -1, -1]);
}

/// The segmentation features in force, each segment's enabled features as a mask.
#[test]
fn describes_segmentation() {
    let jobs = jobs("segments");
    let segmented: Vec<_> = jobs
        .iter()
        .filter(|j| j.job.header.segmentation.enabled)
        .collect();
    assert!(!segmented.is_empty());
    for j in segmented {
        let s = &j.job.header.segmentation;
        let p = std_picture(&j.job.header, false);
        assert!(p.info.flags & picture_flags::SEGMENTATION_ENABLED != 0);
        let seg = &p.segmentation;
        assert_eq!(
            seg.flags & segmentation_flags::UPDATE_MAP != 0,
            s.update_map
        );
        assert_eq!(
            seg.flags & segmentation_flags::ABS_OR_DELTA_UPDATE != 0,
            s.abs_or_delta_update
        );
        assert_eq!(seg.segmentation_tree_probs, s.tree_probs);
        assert_eq!(seg.segmentation_pred_prob, s.pred_probs);
        assert_eq!(seg.feature_data, s.feature_data);
        for (m, f) in seg.feature_enabled.iter().zip(&s.feature_enabled) {
            assert_eq!(*m, mask(f));
        }
    }
    assert!(jobs.iter().any(|j| {
        std_picture(&j.job.header, false)
            .segmentation
            .feature_enabled[1]
            & 1
            != 0
    }));
}

/// The compressed header starts after the uncompressed one and the tiles after both; a frame
/// with no tile bytes after its headers is refused.
#[test]
fn places_the_headers_and_tiles() {
    for j in jobs("tiles").into_iter().chain(jobs("odd")) {
        let h = &j.job.header;
        let (offsets, names) = named(&j.job).unwrap();
        assert_eq!(offsets[0], h.uncompressed_size);
        assert_eq!(
            offsets[1],
            h.uncompressed_size + u32::from(h.compressed_size)
        );
        assert_eq!(names, j.job.names.map_or([-1; 3], |n| n.map(i32::from)));
    }
    let mut j = jobs("odd").swap_remove(1);
    let end = offsets(&j.job).unwrap()[1] as usize;
    j.job.bitstream.truncate(end + 1);
    assert!(offsets(&j.job).is_ok());
    j.job.bitstream.truncate(end);
    assert!(offsets(&j.job).is_err());
    j.job.header.uncompressed_size = 0;
    assert!(offsets(&j.job).is_err());
}

/// Each reference slot is bound once, however many names point at it.
#[test]
fn binds_each_reference_slot_once() {
    let mut j = jobs("altref").swap_remove(1);
    j.job.names = Some([3, 1, 3]);
    assert_eq!(j.references(), [3, 1]);
    j.job.names = None;
    assert!(j.references().is_empty());
}

/// A VP9 profile asks for VP9's extension and decode operation, with its profile structure.
#[test]
fn names_vp9s_extension_and_operation() {
    let format = jobs("ten-bit")[0].job.format;
    let profile = Profile::of(&format);
    assert_eq!(profile.extensions()[2], ffi::EXTENSION);
    assert_eq!(profile.operation().as_raw(), ffi::OPERATION);
    assert_eq!(profile.describe(), "VP9 Profile 2 4:2:0 10-bit");
    profile.with(|info, _| {
        assert_eq!(info.video_codec_operation.as_raw(), ffi::OPERATION);
        // SAFETY: the chain's first structure is the VP9 profile structure `with` keeps alive
        // for the call; `as_ref` refuses a null pointer.
        let codec = unsafe { info.p_next.cast::<ffi::ProfileInfo>().as_ref() }
            .expect("a VP9 profile chains its codec structure");
        assert_eq!(codec.s_type.as_raw(), 1_000_514_003);
        assert_eq!(codec.std_profile, 2);
    });
}

/// VP9 codes no level, so a stream passes as the lowest, and the device's sizes and slots
/// decide.
#[test]
fn fits_vp9_streams_by_size_and_slots() {
    let format = jobs("tiles")[0].job.format;
    assert_eq!(format.codec, Codec::Vp9);
    let answer = Answer {
        min_extent: [64, 64],
        max_extent: [4096, 4096],
        granularity: [16, 16],
        max_dpb_slots: 9,
        max_references: 3,
        flags: vk::VideoDecodeCapabilityFlagsKHR::DPB_AND_OUTPUT_COINCIDE.as_raw(),
        max_level: 0,
        ..Answer::default()
    };
    let caps = fit(&answer, &format).unwrap();
    assert_eq!(caps.extent, [512, 64]);
    let few = Answer {
        max_dpb_slots: 8,
        ..answer
    };
    assert!(fit(&few, &format).is_err());
    let large = Answer {
        min_extent: [128, 128],
        ..answer
    };
    assert!(fit(&large, &format).is_err());
}

/// The CRC-32 of each frame the GPU decodes from the VP9 stream `name` of this crate's test
/// files, in the order it puts them out, and what the stream held besides.
fn decoded(name: &str) -> Result<(Vec<u32>, Stats), DecodeError> {
    let limits = Limits::default();
    let gpu = crate::vulkan::shared_gpu();
    let mut decoder = gpu.vp9_decoder(None, &limits);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(format!("{name}.ivf"));
    let mut crcs = Vec::new();
    let mut sink = |frame: &crate::decode::Frame<'_>| {
        crcs.push(pieria_bits::crc32_ieee(frame.data));
        Ok(())
    };
    for chunk in ivf_chunks(&path) {
        decoder.push(&chunk, &mut sink)?;
    }
    decoder.finish(&mut sink)?;
    let stats = decoder.stats();
    Ok((crcs, stats))
}

/// Run on a machine whose GPU decodes VP9 through Vulkan Video, as the H.264 test says
/// (`decoder/tests.rs`). Each stream's frames must be those ffmpeg's VP9 decoder puts out
/// (`tests/files/make.sh`), bit for bit, in its order, with none dropped.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes VP9"]
fn decodes_every_vp9_frame_as_ffmpeg_does() {
    crate::vulkan::on_gpu_thread(|| {
        for name in [
            "vp9-altref-256x144",
            "vp9-ten-bit-256x144",
            "vp9-segments-256x144",
            "vp9-resilient-256x144",
            "vp9-tiles-512x256",
            "vp9-tile-rows-256x256",
            "vp9-odd-201x145",
        ] {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/files")
                .join(format!("{name}.crc"));
            let expected: Vec<u32> = std::fs::read_to_string(path)
                .unwrap()
                .lines()
                .map(|line| u32::from_str_radix(line, 16).unwrap())
                .collect();
            let (crcs, stats) = decoded(name).unwrap();
            assert_eq!(crcs, expected, "{name}");
            assert_eq!(stats.dropped_pictures, 0, "{name}");
        }
    });
}

/// Every job of one of this crate's VP9 test streams, through the Vulkan decoder's front end.
fn gpu_jobs(name: &str) -> Vec<Vp9Job> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(format!("{name}.ivf"));
    let mut front = <Front as FrontEnd>::new(&Limits::default());
    let mut steps = Vec::new();
    for chunk in ivf_chunks(&path) {
        front.push(&chunk, &mut steps).unwrap();
    }
    assert_eq!(front.stats().dropped_pictures, 0, "{name}");
    // None is refused by the checks against NVIDIA's sizes: each stream keeps one size.
    for step in &steps {
        if let Step::Decode(j) = step {
            let h = &j.job.header;
            let references = vec![h.size; j.references().len()];
            let frame = (h.size, h.intra(), j.job.names.is_some());
            check_sizes(frame, &references, SESSION).unwrap();
        }
    }
    steps
        .into_iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(*job),
            _ => None,
        })
        .collect()
}

/// The GPU test's streams hold what `tests/files/make.sh` says they do, so the test covers it.
#[test]
fn the_gpu_tests_streams_hold_what_they_say() {
    let altref = gpu_jobs("vp9-altref-256x144");
    assert!(altref.iter().any(|j| !j.job.header.show_frame));
    assert!(altref.iter().any(|j| j.job.header.reference_mode != 0));
    assert!(altref.iter().any(|j| j.use_prev_frame_mvs));
    assert!(
        altref
            .iter()
            .all(|j| !j.job.header.frame_parallel_decoding_mode)
    );
    let ten = gpu_jobs("vp9-ten-bit-256x144");
    assert!(
        ten.iter()
            .all(|j| j.job.format.bit_depth == 10 && j.job.header.profile == 2)
    );
    assert!(ten.iter().any(|j| !j.job.header.show_frame));
    let segments = gpu_jobs("vp9-segments-256x144");
    assert!(segments.iter().any(|j| j.job.header.segmentation.enabled));
    let resilient = gpu_jobs("vp9-resilient-256x144");
    assert!(resilient.iter().all(|j| j.job.header.error_resilient_mode));
    let tiles = gpu_jobs("vp9-tiles-512x256");
    assert!(tiles.iter().all(|j| j.job.header.tile_cols_log2 == 1));
    let rows = gpu_jobs("vp9-tile-rows-256x256");
    assert!(rows.iter().all(|j| j.job.header.tile_rows_log2 == 2));
    let odd = gpu_jobs("vp9-odd-201x145");
    assert!(odd.iter().all(|j| j.job.header.size == [201, 145]));
}

/// What the session takes: pictures from 128x128 (NVIDIA's smallest) to 4096x4096.
const SESSION: ([u32; 2], [u32; 2]) = ([128, 128], [4096, 4096]);

/// Frame and reference sizes are checked against the device's smallest and the session's
/// pictures before anything reaches a driver, and references against the frame's type.
#[test]
fn checks_frame_and_reference_sizes() {
    let refused = |r: Result<(), DecodeError>| matches!(r, Err(DecodeError::Unsupported(_)));
    // A 64x64 intra-only frame after a 256x256 key frame, below the device's smallest.
    let small = ([64, 64], true, false);
    assert!(refused(check_sizes(small, &[], SESSION)));
    assert!(check_sizes(([256, 256], true, false), &[], SESSION).is_ok());
    assert!(refused(check_sizes(
        ([4104, 64], true, false),
        &[],
        SESSION
    )));
    // A reference below the device's smallest, or past the session's pictures.
    let inter = ([256, 256], false, true);
    assert!(refused(check_sizes(
        inter,
        &[[256, 256], [64, 256]],
        SESSION
    )));
    assert!(refused(check_sizes(inter, &[[256, 4200]], SESSION)));
    assert!(check_sizes(inter, &[[256, 256], [512, 128]], SESSION).is_ok());
    // References must match the frame's type.
    for typed in [([256, 256], true, true), ([256, 256], false, false)] {
        assert!(matches!(
            check_sizes(typed, &[], SESSION),
            Err(DecodeError::Internal(_))
        ));
    }
}

/// Each reference a frame names must be one it may be scaled from: at most twice its size and
/// at least a sixteenth, as 7.2.5 bounds them, not only one of the three as `pieria-headers`
/// asks.
#[test]
fn refuses_any_reference_outside_the_scaling_bounds() {
    let refused = |r: Result<(), DecodeError>| matches!(r, Err(DecodeError::Unsupported(_)));
    let frame = ([128, 128], false, true);
    // After a 4096x4096 key frame and a 128x128 intra-only frame: LAST the intra-only frame,
    // GOLDEN the key frame, 32 times as large.
    assert!(refused(check_sizes(
        frame,
        &[[128, 128], [4096, 4096]],
        SESSION
    )));
    assert!(check_sizes(frame, &[[128, 128], [256, 256]], SESSION).is_ok());
    assert!(refused(check_sizes(frame, &[[256, 258]], SESSION)));
    // Sixteen times as large as a reference, and one sample past it.
    assert!(check_sizes(([2048, 2048], false, true), &[[128, 128]], SESSION).is_ok());
    assert!(refused(check_sizes(
        ([2049, 2048], false, true),
        &[[128, 128]],
        SESSION
    )));
}

/// An intra-only or error resilient frame resetting a coded frame context other than 0
/// (`reset_frame_context` 2) is refused: the structure can't name both that context and the
/// one the frame decodes with.
#[test]
fn refuses_a_reset_of_a_context_other_than_the_one_decoded_with() {
    let mut h = header("altref", 1);
    h.intra_only = true;
    h.reset_frame_context = 2;
    h.coded_frame_context_idx = 1;
    h.frame_context_idx = 0;
    assert!(matches!(
        refuse(&h, None, false),
        Err(DecodeError::Unsupported(_))
    ));
    h.coded_frame_context_idx = 0;
    assert!(refuse(&h, None, false).is_ok());
    h.coded_frame_context_idx = 3;
    h.reset_frame_context = 3;
    assert!(refuse(&h, None, false).is_ok());
    h.intra_only = false;
    h.error_resilient_mode = true;
    h.reset_frame_context = 2;
    assert!(refuse(&h, None, false).is_err());
}

/// After a frame is shown again, an inter frame of the same size that isn't error resilient is
/// refused, whether or not the frame decoded before it was shown; nothing else is.
#[test]
fn refuses_an_inter_frame_after_a_frame_shown_again() {
    let jobs: Vec<Job> = jobs("altref").into_iter().map(|j| j.job).collect();
    let (key, inter) = (jobs[0].clone(), jobs[1].clone());
    assert!(!inter.header.intra() && !inter.header.error_resilient_mode);
    let decode = |job: &Job| Step::Decode(Box::new(job.clone()));
    let output = |slot| Step::Output {
        slot,
        order: 0,
        tag: None,
    };
    for shown in [true, false] {
        let mut front = <Front as FrontEnd>::new(&Limits::default());
        let mut first = key.clone();
        first.header.show_frame = shown;
        assert!(front.step(decode(&first)).is_ok());
        if shown {
            assert!(front.step(output(first.slot)).is_ok());
        }
        // Without a frame shown again, the next frame decodes.
        let mut plain = <Front as FrontEnd>::new(&Limits::default());
        assert!(plain.step(decode(&first)).is_ok());
        if shown {
            assert!(plain.step(output(first.slot)).is_ok());
        }
        assert!(plain.step(decode(&inter)).is_ok());
        // Shown again: refused.
        assert!(front.step(output(first.slot)).is_ok());
        assert!(matches!(
            front.step(decode(&inter)),
            Err(DecodeError::Unsupported(_))
        ));
        // An intra frame, or one of another size, is decoded after it.
        let mut other = inter.clone();
        other.header.size = [64, 64];
        let mut again = <Front as FrontEnd>::new(&Limits::default());
        assert!(again.step(decode(&first)).is_ok());
        assert!(again.step(output(first.slot)).is_ok());
        if shown {
            assert!(again.step(output(first.slot)).is_ok());
        }
        assert!(again.step(decode(&other)).is_ok());
        assert!(again.step(decode(&key)).is_ok());
    }
}
