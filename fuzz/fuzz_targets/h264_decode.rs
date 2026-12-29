//! Reads any bytes as an H.264 stream the way the GPU decoder's front end does: split into NAL
//! units by start codes, each handed to `pieria_gpu::decode::Stream`, then the end of the stream.
//! Nothing panics, and every step is one a driver can be handed: each picture decodes into a
//! slot below its format's count, at most 17, with at most its format's references, each in a
//! distinct slot below the count and none in the picture's own; its slices each follow a start
//! code, at offsets that rise and lie inside its bitstream, which stays within the limits; a
//! filled frame and the picture it is filled from are in distinct slots; and a slot is read out
//! only once something was decoded into it; and NVDEC's parameters can be laid out for every
//! picture. A refusal stops the stream, as it stops a decoder.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_gpu::decode::{Job, Step, Stream};
use pieria_headers::nal::annex_b;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 1 << 16,
        ..Limits::default()
    };
    let mut stream = Stream::new(&limits);
    let mut steps = Vec::new();
    let mut decoded = [false; 17];
    let mut refused = false;
    for nal in annex_b(data) {
        if stream.push(nal, &mut steps).is_err() {
            refused = true;
            break;
        }
        check(&steps, &mut decoded, &limits);
        steps.clear();
    }
    if !refused {
        stream.finish(&mut steps);
        check(&steps, &mut decoded, &limits);
    }
});

fn check(steps: &[Step], decoded: &mut [bool; 17], limits: &Limits) {
    for step in steps {
        match step {
            Step::Decode(job) => {
                check_job(job, limits);
                pieria_nvenc::nvdec::check_h264(job).unwrap();
                decoded[usize::from(job.slot)] = true;
            }
            Step::Conceal { from, to } => {
                assert!(from != to && *from < 17 && *to < 17);
                assert!(decoded[usize::from(*from)]);
            }
            Step::Output { slot, .. } => assert!(decoded[usize::from(*slot)]),
        }
    }
}

fn check_job(job: &Job, limits: &Limits) {
    let f = job.format;
    assert!(f.slots >= 2 && f.slots <= 17 && job.slot < f.slots);
    assert!(f.references >= 1 && job.references.len() <= usize::from(f.references));
    for (i, r) in job.references.iter().enumerate() {
        assert!(r.slot < f.slots && r.slot != job.slot);
        assert!(job.references[..i].iter().all(|o| o.slot != r.slot));
    }
    let [x, y, width, height] = f.crop;
    assert!(width > 0 && height > 0 && width % 2 == 0 && height % 2 == 0);
    assert!(x % 2 == 0 && y % 2 == 0);
    assert!(x + width <= f.coded_extent[0] && y + height <= f.coded_extent[1]);
    assert!(job.bitstream.len() as u64 <= limits.max_allocation);
    assert!(!job.slice_offsets.is_empty());
    let mut last = None;
    for &offset in &job.slice_offsets {
        let at = offset as usize;
        assert!(last.is_none_or(|l| l < offset));
        assert_eq!(job.bitstream.get(at..at + 3), Some(&[0u8, 0, 1][..]));
        assert!(job.bitstream.len() > at + 3);
        last = Some(offset);
    }
}
