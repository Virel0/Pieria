use std::path::PathBuf;

use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::av1::Stream;

use super::*;

/// Every frame to decode of `pieria-gpu`'s test stream `name`.
fn jobs(name: &str) -> Vec<Job> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-gpu/tests/files")
        .join(format!("{name}.obu"));
    let data = std::fs::read(path).unwrap();
    let limits = Limits::default();
    let mut stream = Stream::new(&limits);
    let mut steps = Vec::new();
    for unit in pieria_headers::av1::temporal_units(&data, &limits).unwrap() {
        stream.push(unit, &mut steps).unwrap();
    }
    steps
        .into_iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(*job),
            _ => None,
        })
        .collect()
}

fn surface(job: &Job) -> [u32; 2] {
    job.setup.size.map(|s| s.next_multiple_of(2))
}

#[test]
fn each_tile_is_given_its_first_byte_and_the_byte_after_its_last() {
    let job = &jobs("av1-tiles-512x256")[0];
    let p = picture(job, surface(job), [1, 1], &[0; 9]).unwrap();
    assert_eq!(p.slices, 4);
    let expected: Vec<u32> = job
        .tiles
        .iter()
        .flat_map(|t| [t.offset, t.offset + t.size])
        .collect();
    assert_eq!(p.offsets, expected);
    assert_eq!(p.av1.tiling_bits & 0xffff, 0x0202);
    assert_eq!(p.macroblocks, [32, 16]);
}

#[test]
fn references_are_named_by_surface_with_every_reference_slot_mapped() {
    let all = jobs("av1-access-256x144");
    let key = &all[0];
    let p = picture(key, surface(key), [1, 1], &[0; 9]).unwrap();
    assert_eq!(p.av1.primary_ref_frame, NO_SURFACE);
    assert!(p.intra && p.reference);
    let mut widths = [0; 9];
    widths[0] = 256;
    for job in all.iter().skip(1).filter(|j| j.names.is_some()) {
        let p = picture(job, surface(job), [1, 1], &widths).unwrap();
        let names = job.names.unwrap();
        let held = job.pictures.map(|s| s.unwrap());
        assert_eq!(p.av1.ref_frame_map, held);
        for (i, r) in p.av1.ref_frame.iter().enumerate() {
            assert_eq!(r.index, names[i]);
            assert_eq!(held[usize::from(job.header.ref_frame_idx[i])], names[i]);
        }
        let primary = job.header.primary_ref_frame;
        let expected = names
            .get(usize::from(primary))
            .copied()
            .unwrap_or(NO_SURFACE);
        assert_eq!(p.av1.primary_ref_frame, expected);
    }
}

#[test]
fn a_reference_is_given_its_width_before_upscaling() {
    let all = jobs("av1-superres-256x144");
    let job = all.iter().find(|j| j.names.is_some()).unwrap();
    let mut widths = [0; 9];
    widths[usize::from(job.names.unwrap()[0])] = 171;
    let p = picture(job, surface(job), [1, 1], &widths).unwrap();
    assert_eq!(p.av1.ref_frame[0].width, 171);
    assert_eq!(p.av1.width, 256);
}

#[test]
fn restoration_and_cdef_are_given_as_the_driver_decodes_them() {
    assert_eq!([32, 64, 128, 256].map(restoration_size), [0, 1, 2, 3]);
    assert_eq!([0, 1, 2, 4].map(coded_sec_strength), [0, 1, 2, 3]);
}

#[test]
fn a_job_naming_what_the_decoder_lacks_is_refused() {
    let all = jobs("av1-access-256x144");
    let job = all.iter().find(|j| j.names.is_some()).unwrap();
    let s = surface(job);
    assert!(picture(job, s, [1, 1], &[0; 9]).is_ok());
    let mut bad = job.clone();
    bad.slot = 9;
    assert!(picture(&bad, s, [1, 1], &[0; 9]).is_err());
    let mut bad = job.clone();
    bad.pictures[3] = Some(9);
    assert!(picture(&bad, s, [1, 1], &[0; 9]).is_err());
    let mut bad = job.clone();
    bad.tiles[0].size = u32::try_from(bad.bitstream.len()).unwrap();
    assert!(picture(&bad, s, [1, 1], &[0; 9]).is_err());
    // A frame larger than the surfaces, or smaller than the device's smallest.
    assert!(picture(job, [s[0] - 2, s[1]], [1, 1], &[0; 9]).is_err());
    assert!(picture(job, s, [s[0] + 2, 1], &[0; 9]).is_err());
}
