use std::path::PathBuf;
use std::sync::Arc;

use pieria_core::Limits;
use pieria_gpu::decode::{Step, Stream};
use pieria_headers::Colour;
use pieria_headers::h264::Vui;
use pieria_headers::nal::annex_b;

use super::*;
use crate::ffi::h264::PICTURE_INVALID;

/// Each picture to decode in a stream of the GPU crate's tests or the headers crate's.
fn jobs(path: &str) -> Vec<Job> {
    let data = std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for nal in annex_b(&data) {
        stream.push(nal, &mut steps).unwrap();
    }
    stream.finish(&mut steps);
    steps
        .into_iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(*job),
            _ => None,
        })
        .collect()
}

/// Surface `100 + s` for each slot `s`.
fn surfaces(job: &Job) -> Vec<u32> {
    (0..u32::from(job.format.slots)).map(|s| 100 + s).collect()
}

/// The buffers of every picture of `path`, each checked against its job: the picture decodes
/// into its slot's surface, every list entry is one of its reference frames, and every slice
/// points at its NAL unit's header, past the start code.
fn checked(path: &str) -> Vec<Buffers> {
    let mut all = Vec::new();
    for job in jobs(path) {
        let surfaces = surfaces(&job);
        let b = buffers(&job, &surfaces, &[], &Limits::default()).unwrap();
        assert_eq!(b.picture.curr_pic.picture_id, 100 + u32::from(job.slot));
        let ids: Vec<u32> = b
            .picture
            .reference_frames
            .iter()
            .map(|r| r.picture_id)
            .collect();
        assert_eq!(b.slices.len(), job.slice_offsets.len());
        for (s, &offset) in b.slices.iter().zip(&job.slice_offsets) {
            assert_eq!(s.slice_data_offset, offset + 3);
            let header = job.bitstream[s.slice_data_offset as usize];
            assert!(matches!(header & 0x1f, 1 | 5));
            assert!(s.slice_data_offset + s.slice_data_size <= job.bitstream.len() as u32);
            let entries = s.ref_pic_list0.iter().chain(&s.ref_pic_list1);
            for e in entries.filter(|e| e.flags & PICTURE_INVALID == 0) {
                assert!(
                    ids.contains(&e.picture_id),
                    "{path}: a list entry not stored"
                );
            }
        }
        all.push(b);
    }
    all
}

#[test]
fn lists_name_only_stored_frames() {
    let pyramid = checked("../pieria-gpu/tests/files/pyramid-176x144.h264");
    let b_slices = pyramid
        .iter()
        .flat_map(|b| &b.slices)
        .filter(|s| s.slice_type == 1)
        .count();
    assert!(b_slices > 0);
    let p = pyramid
        .iter()
        .flat_map(|b| &b.slices)
        .find(|s| s.slice_type == 0)
        .unwrap();
    assert_eq!(p.ref_pic_list0[0].flags, PICTURE_SHORT_TERM);
    assert_eq!(
        p.ref_pic_list0[usize::from(p.num_ref_idx_l0_active_minus1) + 1],
        Picture::INVALID
    );
    checked("../pieria-gpu/tests/files/mbaff-176x144.h264");
    checked("../pieria-headers/tests/files/h264/refs.h264");
    checked("../pieria-headers/tests/files/h264/baseline.h264");
}

#[test]
fn fills_every_weight_of_an_explicit_table() {
    let pyramid = checked("../pieria-gpu/tests/files/pyramid-176x144.h264");
    let weighted = pyramid
        .iter()
        .flat_map(|b| &b.slices)
        .find(|s| s.luma_weight_l0_flag == 1)
        .unwrap();
    let active = usize::from(weighted.num_ref_idx_l0_active_minus1) + 1;
    assert!(weighted.luma_weight_l0[..active].iter().all(|&w| w != 0));
    assert!(weighted.luma_weight_l0[active..].iter().all(|&w| w == 0));
    assert_eq!(weighted.chroma_weight_l0_flag, 1);
}

#[test]
fn puts_scaling_lists_in_raster_order() {
    let mut lists = ScalingLists::FLAT;
    lists.list_4x4[0] = std::array::from_fn(|i| i as u8);
    lists.list_8x8[1] = std::array::from_fn(|i| i as u8);
    let iq = iq_matrix(&lists);
    // Zig-zag order: the second coded value lies right of the first, the third below it.
    assert_eq!(&iq.scaling_list_4x4[0][..6], &[0, 1, 5, 6, 2, 4]);
    assert_eq!(iq.scaling_list_8x8[1][8], 2);
    assert_eq!(iq.scaling_list_8x8[1][63], 63);
    assert_eq!(iq.scaling_list_4x4[1], [16; 16]);
    for scan in [&ZIGZAG_4X4[..], &ZIGZAG_8X8[..]] {
        let mut seen = scan.to_vec();
        seen.sort_unstable();
        assert!(seen.iter().enumerate().all(|(i, &v)| i == v));
    }
    let high = checked("../pieria-headers/tests/files/h264/high.h264");
    assert_ne!(high[0].iq.scaling_list_8x8[0], [16; 64]);
}

#[test]
fn marks_frames_inferred_for_a_gap_unless_filled() {
    let jobs = jobs("../pieria-headers/tests/files/h264/gaps.h264");
    let job = jobs
        .iter()
        .find(|j| j.references.iter().any(|r| r.info.non_existing))
        .unwrap();
    let surfaces = surfaces(job);
    let gap = job
        .references
        .iter()
        .find(|r| r.info.non_existing)
        .unwrap()
        .slot;
    let flags = |filled: &[bool]| {
        let b = buffers(job, &surfaces, filled, &Limits::default()).unwrap();
        b.picture
            .reference_frames
            .iter()
            .find(|r| r.picture_id == 100 + u32::from(gap))
            .unwrap()
            .flags
    };
    assert_ne!(flags(&[]) & PICTURE_NON_EXISTING, 0);
    let mut filled = vec![false; 17];
    filled[usize::from(gap)] = true;
    assert_eq!(flags(&filled) & PICTURE_NON_EXISTING, 0);
}

#[test]
fn refuses_slots_without_surfaces_and_slices_past_the_data() {
    let mut job = jobs("../pieria-gpu/tests/files/pyramid-176x144.h264").remove(3);
    let surfaces = surfaces(&job);
    assert!(buffers(&job, &surfaces[..1], &[], &Limits::default()).is_err());
    job.slice_offsets[0] = job.bitstream.len() as u32;
    assert!(buffers(&job, &surfaces, &[], &Limits::default()).is_err());
}

#[test]
fn leaves_out_a_slice_with_no_slice_data() {
    let mut job = jobs("../pieria-gpu/tests/files/pyramid-176x144.h264").remove(0);
    let surfaces = surfaces(&job);
    let bits = job.slices[0].header.header_bits as usize;
    job.bitstream
        .truncate(job.slice_offsets[0] as usize + 3 + bits / 8);
    assert!(
        buffers(&job, &surfaces, &[], &Limits::default())
            .unwrap()
            .slices
            .is_empty()
    );
}

#[test]
fn refuses_a_slice_past_what_vaapi_names_as_unsupported() {
    let mut job = jobs("../pieria-gpu/tests/files/pyramid-176x144.h264").remove(0);
    job.slices[0].header.first_mb_in_slice = 70_000;
    let refused = buffers(&job, &surfaces(&job), &[], &Limits::default()).unwrap_err();
    assert!(
        matches!(refused, DecodeError::Unsupported(_)),
        "{refused:?}"
    );
}

#[test]
fn keeps_slice_parameters_within_the_largest_allocation() {
    // 4096x2304 with a slice a macroblock is 36,864 slices, 115 MB of slice parameters: past the
    // default 64 MiB. Here a picture of three slices against room for two.
    let mut job = jobs("../pieria-gpu/tests/files/pyramid-176x144.h264").remove(0);
    let one = job.slices[0].clone();
    job.slices = vec![one; 3];
    let limits = Limits {
        max_allocation: 2 * size_of::<SliceParameterBuffer>() as u64,
        ..Limits::default()
    };
    let refused = buffers(&job, &surfaces(&job), &[], &limits).unwrap_err();
    assert!(matches!(refused, DecodeError::Limit(_)), "{refused:?}");
}

#[test]
fn a_picture_says_its_own_sequence_s_colour() {
    let mut job = jobs("../pieria-gpu/tests/files/pyramid-176x144.h264").remove(0);
    Arc::make_mut(&mut job.sps).vui = None;
    assert_eq!(crate::decoder::Picture::colour(&job), Some((0, false)));
    let vui = Vui {
        chroma_sample_loc: Some((2, 1)),
        colour: Some(Colour {
            primaries: 1,
            transfer: 1,
            matrix: 1,
            full_range: true,
        }),
        ..Vui::default()
    };
    Arc::make_mut(&mut job.sps).vui = Some(vui);
    assert_eq!(crate::decoder::Picture::colour(&job), Some((2, true)));
}
