use std::path::PathBuf;

use pieria_gpu::decode::Step;
use pieria_headers::nal::annex_b;

use super::*;
use crate::nvdec::units::check;

/// Each picture to decode in a stream of another crate's tests, `pieria-gpu`'s or
/// `pieria-vaapi`'s.
fn jobs(name: &str) -> Vec<Job> {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let data = ["pieria-gpu", "pieria-vaapi"]
        .iter()
        .find_map(|c| std::fs::read(crates.join(c).join("tests/files").join(name)).ok())
        .unwrap();
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for nal in annex_b(&data) {
        stream.push(nal, &mut steps).unwrap();
    }
    stream.finish(&mut steps);
    let decoded = steps.into_iter().filter_map(|s| match s {
        Step::Decode(job) => Some(*job),
        _ => None,
    });
    decoded.collect()
}

#[test]
fn the_current_lists_are_places_among_the_stored_pictures() {
    let mut lists = [0; 2];
    for job in jobs("hevc-pyramid-176x144.h265") {
        assert_eq!(check(&job), Ok(()));
        let p = parameters(&job).unwrap();
        assert_eq!(p.curr_pic_order_cnt_val, job.picture.poc);
        let (used, unused) = p.ref_pic_idx.split_at(job.references.len());
        let slots: Vec<i32> = job.references.iter().map(|r| i32::from(r.slot)).collect();
        assert_eq!(used, slots);
        assert!(unused.iter().all(|&s| s == -1));
        for (list, count, wanted) in [
            (
                p.ref_pic_set_st_curr_before,
                p.num_poc_st_curr_before,
                &job.picture.st_curr_before,
            ),
            (
                p.ref_pic_set_st_curr_after,
                p.num_poc_st_curr_after,
                &job.picture.st_curr_after,
            ),
        ] {
            let named = list.iter().take(count as usize);
            let named: Vec<u8> = named
                .map(|&at| p.ref_pic_idx[usize::from(at)] as u8)
                .collect();
            assert_eq!(named, *wanted);
        }
        // Those before it have lower counts, those after it higher ones.
        let poc = |at: u8| p.pic_order_cnt_val[usize::from(at)];
        if p.num_poc_st_curr_before > 0 {
            lists[0] += 1;
            assert!(poc(p.ref_pic_set_st_curr_before[0]) < job.picture.poc);
        }
        if p.num_poc_st_curr_after > 0 {
            lists[1] += 1;
            assert!(poc(p.ref_pic_set_st_curr_after[0]) > job.picture.poc);
        }
        assert_eq!(
            p.num_poc_total_curr,
            p.num_poc_st_curr_before + p.num_poc_st_curr_after + p.num_poc_lt_curr
        );
    }
    assert!(lists.iter().all(|&l| l > 0));
}

#[test]
fn scaling_lists_are_handed_over_as_coded_and_flat_where_there_are_none() {
    let job = &jobs("hevc-scaling-176x144.h265")[0];
    let p = parameters(job).unwrap();
    assert_eq!(p.scaling_list_enable_flag, 1);
    let sent = job.pps.scaling_list_data.or(job.sps.scaling_list_data);
    let sent = sent.unwrap_or(ScalingLists::DEFAULT);
    assert_eq!(p.scaling_list_8x8, sent.list_8x8);
    assert_eq!(p.scaling_list_dc_32x32, sent.dc_32x32);
    let p = parameters(&jobs("hevc-pyramid-176x144.h265")[0]).unwrap();
    assert_eq!(p.scaling_list_enable_flag, 0);
    assert_eq!(p.scaling_list_32x32, [[16; 64]; 2]);
}

#[test]
fn ten_bit_pictures_say_so() {
    let p = parameters(&jobs("hevc-main10-176x144.h265")[0]).unwrap();
    assert_eq!((p.bit_depth_luma_minus8, p.bit_depth_chroma_minus8), (2, 2));
    assert_eq!((p.irap_pic_flag, p.pic_width_in_luma_samples), (1, 176));
}

#[test]
fn refuses_surfaces_past_the_decoders_and_lists_of_pictures_not_stored() {
    let all = jobs("hevc-pyramid-176x144.h265");
    let good = all
        .iter()
        .find(|j| !j.picture.st_curr_before.is_empty())
        .unwrap();
    let mut past = good.clone();
    past.references[0].slot = past.format.slots;
    let mut own = good.clone();
    own.references[0].slot = own.slot;
    let mut unstored = good.clone();
    unstored.picture.st_curr_before = vec![good.slot];
    let mut many = good.clone();
    many.picture.lt_curr = vec![good.references[0].slot; 9];
    for job in [past, own, unstored, many] {
        assert!(check(&job).is_err());
    }
}
