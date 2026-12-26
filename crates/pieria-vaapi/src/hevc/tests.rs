use std::path::PathBuf;
use std::sync::Arc;

use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::hevc::Stream;
use pieria_headers::hevc::PredWeight;
use pieria_headers::hevc::{SignalType, Vui};
use pieria_headers::nal::annex_b;

use super::*;
use crate::ffi::hevc::PICTURE_INVALID;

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

/// The buffers of every picture of `path`, each checked against its job: the picture decodes
/// into its slot's surface, every list entry indexes a valid reference frame, the current lists
/// are flagged on their frames, and every segment points at its NAL unit's header.
fn checked(path: &str) -> Vec<Buffers> {
    let mut all = Vec::new();
    for job in jobs(path) {
        let surfaces: Vec<u32> = (0..u32::from(job.format.slots)).map(|s| 100 + s).collect();
        let b = buffers(&job, &surfaces, &Limits::default())
            .unwrap()
            .unwrap();
        assert_eq!(b.picture.curr_pic.picture_id, 100 + u32::from(job.slot));
        let refs = &b.picture.reference_frames;
        let current = refs.iter().filter(|r| r.flags & 0x70 != 0).count();
        let p = &job.picture;
        assert_eq!(
            current,
            p.st_curr_before.len() + p.st_curr_after.len() + p.lt_curr.len()
        );
        for (i, s) in b.slices.iter().enumerate() {
            assert_eq!(s.slice_data_offset, job.slice_offsets[i] + 3);
            assert_eq!(s.long_slice_flags & 1, u32::from(i + 1 == b.slices.len()));
            assert!(s.slice_data_byte_offset < s.slice_data_size);
            for &e in s
                .ref_pic_list
                .iter()
                .flatten()
                .filter(|&&e| e != NO_REFERENCE)
            {
                assert_eq!(refs[usize::from(e)].flags & PICTURE_INVALID, 0, "{path}");
            }
        }
        all.push(b);
    }
    all
}

#[test]
fn lists_index_only_stored_pictures() {
    let pyramid = checked("../pieria-gpu/tests/files/hevc-pyramid-176x144.h265");
    let b = pyramid
        .iter()
        .flat_map(|b| &b.slices)
        .find(|s| (s.long_slice_flags >> 2) & 3 == 0)
        .unwrap();
    assert_ne!(b.ref_pic_list[1][0], NO_REFERENCE);
    assert_eq!(
        b.ref_pic_list[0][usize::from(b.num_ref_idx_l0_active_minus1) + 1],
        NO_REFERENCE
    );
    checked("../pieria-gpu/tests/files/hevc-open-gop-176x144.h265");
    checked("../pieria-gpu/tests/files/hevc-cut-176x144.h265");
    checked("../pieria-headers/tests/files/hevc/sublayers.h265");
}

#[test]
fn describes_each_segment_of_a_picture() {
    let slices = checked("../pieria-gpu/tests/files/hevc-slices-176x144.h265");
    let first = &slices[0];
    assert_eq!(first.slices.len(), 3);
    assert!(first.slices[1].slice_segment_address > 0);
    assert!(first.slices.iter().any(|s| s.num_entry_point_offsets > 0));
    let main10 = checked("../pieria-gpu/tests/files/hevc-main10-176x144.h265");
    assert_eq!(main10[0].picture.bit_depth_luma_minus8, 2);
    // `scaling-list=default`: the lists are enabled but sent nowhere, so the defaults apply.
    assert_eq!(main10[0].iq.unwrap().scaling_list_8x8[0][63], 115);
    assert!(
        checked("../pieria-gpu/tests/files/hevc-pyramid-176x144.h265")[0]
            .iq
            .is_none()
    );
}

#[test]
fn puts_scaling_lists_in_raster_order() {
    let mut lists = ScalingLists::DEFAULT;
    lists.list_4x4[0] = std::array::from_fn(|i| i as u8);
    lists.list_32x32[1] = std::array::from_fn(|i| i as u8);
    let iq = iq_matrix(&lists);
    // Up-right diagonal order: the second coded value lies below the first, the third right of it.
    assert_eq!(&iq.scaling_list_4x4[0][..6], &[0, 2, 5, 9, 1, 4]);
    assert_eq!(iq.scaling_list_32x32[1][8], 1);
    assert_eq!(iq.scaling_list_32x32[1][63], 63);
    for scan in [&diagonal::<4, 16>()[..], &diagonal::<8, 64>()[..]] {
        let mut seen = scan.to_vec();
        seen.sort_unstable();
        assert!(seen.iter().enumerate().all(|(i, &v)| i == v));
    }
}

#[test]
fn gives_chroma_offsets_as_derived() {
    let mut params = EMPTY;
    let list = [
        PredWeight {
            luma: Some((3, -5)),
            chroma: Some([(4, 10), (-2, -300)]),
        },
        PredWeight {
            luma: None,
            chroma: None,
        },
    ];
    weights(&list, 6, Lists::l0(&mut params));
    assert_eq!(
        (params.delta_luma_weight_l0[0], params.luma_offset_l0[0]),
        (3, -5)
    );
    assert_eq!(params.delta_chroma_weight_l0[0], [4, -2]);
    // 7-58: Clip3(-128, 127, 128 + offset - ((128 * (64 + delta)) >> 6)).
    assert_eq!(params.chroma_offset_l0[0], [2, -128]);
    assert_eq!(params.delta_luma_weight_l0[1], 0);
    assert_eq!(params.chroma_offset_l0[1], [0, 0]);
}

#[test]
fn refuses_slots_without_surfaces_and_segments_past_the_data() {
    let mut job = jobs("../pieria-gpu/tests/files/hevc-pyramid-176x144.h265").remove(2);
    let surfaces: Vec<u32> = (0..u32::from(job.format.slots)).map(|s| 100 + s).collect();
    assert!(buffers(&job, &surfaces[..1], &Limits::default()).is_err());
    job.slice_offsets[0] = job.bitstream.len() as u32 - 2;
    assert!(buffers(&job, &surfaces, &Limits::default()).is_err());
}

#[test]
fn leaves_out_a_segment_with_no_slice_data() {
    let mut job = jobs("../pieria-gpu/tests/files/hevc-slices-176x144.h265").remove(0);
    let surfaces: Vec<u32> = (0..u32::from(job.format.slots)).map(|s| 100 + s).collect();
    let last = job.slices.len() - 1;
    let end = job.slice_offsets[last] as usize + 3 + job.slices[last].header.data_offset as usize;
    job.bitstream.truncate(end);
    let b = buffers(&job, &surfaces, &Limits::default())
        .unwrap()
        .unwrap();
    assert_eq!(b.slices.len(), last);
    assert_eq!(b.slices[last - 1].long_slice_flags & 1, 1);
}

#[test]
fn drops_a_picture_whose_lists_name_nothing_stored() {
    // A P picture whose set names only pictures that aren't stored, as after an IDR picture and a
    // loss: no stored picture can stand in, so no entry may reach a driver.
    let mut job = jobs("../pieria-gpu/tests/files/hevc-pyramid-176x144.h265")
        .into_iter()
        .find(|j| !j.slices[0].lists.l0.is_empty())
        .unwrap();
    let surfaces: Vec<u32> = (0..u32::from(job.format.slots)).map(|s| 100 + s).collect();
    job.references.clear();
    assert!(
        buffers(&job, &surfaces, &Limits::default())
            .unwrap()
            .is_none()
    );
}

#[test]
fn counts_the_escape_bytes_in_a_slice_header() {
    // Every header of this stream holds an emulation prevention byte (tests/files/make.sh), so the
    // offset with them counted and without differ.
    let pictures = checked("tests/files/hevc-escape-176x144.h265");
    assert_eq!(pictures.len(), 4);
    let jobs = jobs("tests/files/hevc-escape-176x144.h265");
    let headers = jobs.iter().flat_map(|j| &j.slices).map(|s| &s.header);
    for (s, h) in pictures.iter().flat_map(|b| &b.slices).zip(headers) {
        assert!(s.slice_data_num_emu_prevn_bytes > 0);
        // The offset without them, as the header defines it.
        assert_eq!(u64::from(s.slice_data_byte_offset), h.header_bits / 8);
    }
}

#[test]
fn a_picture_says_its_own_sequence_s_colour() {
    let mut job = jobs("../pieria-gpu/tests/files/hevc-pyramid-176x144.h265").remove(0);
    Arc::make_mut(&mut job.sps).vui = None;
    assert_eq!(crate::decoder::Picture::colour(&job), Some((0, false)));
    let vui = Vui {
        chroma_sample_loc: Some((2, 1)),
        signal: Some(SignalType {
            video_format: 5,
            video_full_range: true,
            colour_description: None,
        }),
        ..Vui::default()
    };
    Arc::make_mut(&mut job.sps).vui = Some(vui);
    assert_eq!(crate::decoder::Picture::colour(&job), Some((2, true)));
}
