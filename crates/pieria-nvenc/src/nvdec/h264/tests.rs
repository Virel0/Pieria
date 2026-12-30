use std::path::PathBuf;

use pieria_headers::nal::annex_b;

use super::*;
use crate::nvdec::units::check;

/// A stream of these tests, `pieria-gpu`'s or `pieria-vaapi`'s.
pub(super) fn stream(name: &str) -> Vec<u8> {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    ["pieria-gpu", "pieria-vaapi", "pieria-nvenc"]
        .iter()
        .find_map(|c| std::fs::read(crates.join(c).join("tests/files").join(name)).ok())
        .unwrap()
}

/// Each picture to decode in the stream `name`.
pub(super) fn jobs(name: &str) -> Vec<Job> {
    jobs_of(&annex_b(&stream(name)))
}

/// Each picture to decode in the NAL units `units`.
pub(super) fn jobs_of(units: &[&[u8]]) -> Vec<Job> {
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for nal in units {
        stream.push(nal, &mut steps).unwrap();
    }
    stream.finish(&mut steps);
    let decoded = steps.into_iter().filter_map(|s| match s {
        Step::Decode(job) => Some(*job),
        _ => None,
    });
    decoded.collect()
}

/// `job`'s parameters where every slot holds its own picture but `missing`, which holds none.
fn laid_out(job: &Job, missing: &[u8]) -> H264PicParams {
    let mut places = Places::new();
    for slot in (0..job.format.slots).filter(|s| !missing.contains(s)) {
        assert_eq!(places.decoded(slot, job.format.slots), Some(slot));
    }
    parameters(job, &places).unwrap()
}

#[test]
fn names_the_stored_frames_surfaces_and_leaves_the_rest_unused() {
    let mut most = 0;
    for job in jobs("pyramid-176x144.h264") {
        assert_eq!(check(&job), Ok(()));
        let p = laid_out(&job, &[]);
        assert_eq!(p.curr_field_order_cnt, job.picture.order);
        assert_eq!(p.frame_num, i32::from(job.picture.frame_num));
        assert_eq!(p.ref_pic_flag, i32::from(job.picture.reference));
        let (used, unused) = p.dpb.split_at(job.references.len());
        most = most.max(used.len());
        for (e, r) in used.iter().zip(&job.references) {
            assert_eq!(e.pic_idx, i32::from(r.slot));
            assert_eq!((e.not_existing, e.used_for_reference), (0, 3));
            assert_eq!(e.field_order_cnt, r.info.order);
            assert_eq!(e.frame_idx, i32::from(r.info.frame_num));
        }
        assert!(unused.iter().all(|e| *e == H264DpbEntry::UNUSED));
    }
    assert!(most > 1);
}

#[test]
fn a_frame_nothing_stands_for_does_not_exist() {
    let all = jobs("pyramid-176x144.h264");
    let job = all.iter().find(|j| !j.references.is_empty()).unwrap();
    let e = laid_out(job, &[job.references[0].slot]).dpb[0];
    assert_eq!((e.pic_idx, e.not_existing), (-1, 1));
}

#[test]
fn scaling_lists_are_handed_over_in_raster_order() {
    let job = &jobs("h264-cqm-176x144.h264")[0];
    let p = laid_out(job, &[]);
    let lists = job.pps.scaling_lists(&job.sps);
    assert_ne!(lists.list_8x8[0], [16; 64]);
    // The third coefficient coded is the first of the second row, the last the last.
    assert_eq!(p.weight_scale_4x4[0][4], lists.list_4x4[0][2]);
    assert_eq!(p.weight_scale_8x8[0][8], lists.list_8x8[0][2]);
    assert_eq!(p.weight_scale_8x8[1][63], lists.list_8x8[1][63]);
    let flat = laid_out(&jobs("pyramid-176x144.h264")[0], &[]);
    assert_eq!(flat.weight_scale_4x4, [[16; 16]; 6]);
}

#[test]
fn says_where_frames_code_fields_as_macroblock_pairs() {
    let p = laid_out(&jobs("mbaff-176x144.h264")[0], &[]);
    assert_eq!((p.mbaff_frame_flag, p.frame_mbs_only_flag), (1, 0));
    let p = laid_out(&jobs("h264-cavlc-176x144.h264")[0], &[]);
    assert_eq!((p.mbaff_frame_flag, p.frame_mbs_only_flag), (0, 1));
    assert_eq!(p.entropy_coding_mode_flag, 0);
}

#[test]
fn refuses_surfaces_past_the_decoders() {
    let all = jobs("pyramid-176x144.h264");
    let good = all.iter().find(|j| !j.references.is_empty()).unwrap();
    let mut past = good.clone();
    past.references[0].slot = past.format.slots;
    let mut own = good.clone();
    own.references[0].slot = own.slot;
    let mut outside = good.clone();
    outside.slice_offsets[0] = u32::MAX;
    for job in [past, own, outside] {
        assert!(check(&job).is_err());
    }
}
