//! Reads any bytes as an AV1 stream the way the NVDEC decoder does: `pieria_gpu`'s AV1 front end
//! turns them into frames to decode, and each is laid out as NVDEC takes it
//! (`pieria_nvenc::nvdec::check_av1`) for a decoder whose surfaces are the sequence's largest
//! frame. Nothing panics, and every frame the front end hands on is one NVDEC is given, never
//! refused as naming slots, references or tiles past what the decoder holds. A refusal by the
//! front end stops the stream, as it stops a decoder.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::av1::Stream;
use pieria_headers::av1::temporal_units;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 1 << 12,
        ..Limits::default()
    };
    let units = temporal_units(data, &limits).unwrap_or_else(|_| vec![data]);
    let mut stream = Stream::new(&limits);
    for unit in units {
        let mut steps = Vec::new();
        if stream.push(unit, &mut steps).is_err() {
            break;
        }
        for step in &steps {
            if let Step::Decode(job) = step {
                let surface = job.format.coded_extent.map(|s| s.next_multiple_of(2));
                let fits = |[w, h]: [u32; 2]| w <= surface[0] && h <= surface[1];
                let result = pieria_nvenc::nvdec::check_av1(job, surface, [1, 1]);
                if fits(job.setup.size) && job.references.iter().all(|r| fits(r.info.size)) {
                    assert!(result.is_ok(), "{result:?}");
                }
            }
        }
    }
});
