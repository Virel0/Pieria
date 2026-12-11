//! Reads any bytes as an AV1 stream the way the NVDEC decoder does: `pieria_gpu`'s AV1 front end
//! turns them into frames to decode, the first frame lays out the decoder
//! (`pieria_nvenc::nvdec::Av1Layout`) for a device decoding 16x16 to 8192x8192, and every frame
//! is checked against it and laid out as NVDEC takes it, the tile offsets' check of the driver
//! call included. Nothing panics; a frame is refused exactly where it differs from the first in
//! size, profile or bit depth, never as naming slots, references or tiles past what the decoder
//! holds. A refusal stops the stream, as it stops the decoder.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::av1::Stream;
use pieria_headers::av1::temporal_units;
use pieria_nvenc::nvdec::{Av1Layout, DeviceSizes};

/// A device decoding 16x16 to 8192x8192, as NVIDIA's do.
const DEVICE: DeviceSizes = DeviceSizes {
    smallest: [16, 16],
    largest: [8192, 8192],
    macroblocks: 262_144,
};

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 1 << 12,
        ..Limits::default()
    };
    let units = temporal_units(data, &limits).unwrap_or_else(|_| vec![data]);
    let mut stream = Stream::new(&limits);
    let mut layout: Option<Av1Layout> = None;
    for unit in units {
        let mut steps = Vec::new();
        if stream.push(unit, &mut steps).is_err() {
            break;
        }
        for step in &steps {
            let Step::Decode(job) = step else { continue };
            let l = match layout {
                Some(l) => l,
                None => match Av1Layout::new(job, DEVICE, &limits) {
                    Ok(l) => *layout.insert(l),
                    Err(_) => return,
                },
            };
            let first = l.format();
            let same = job.setup.size == l.size()
                && job.format.bit_depth == first.bit_depth
                && job.format.profile_idc == first.profile_idc;
            let result = l.check(job);
            assert_eq!(result.is_ok(), same, "{result:?}");
            if result.is_err() {
                return;
            }
        }
    }
});
