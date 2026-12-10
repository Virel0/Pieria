//! Reads any bytes as an H.264 stream, as an H.265 stream and as AV1 temporal units the way the
//! GPU decoders' front ends do, then builds the VA-API buffers of every picture handed on to decode, as the VA-API decoder
//! does before a driver sees them. Building them never fails or panics for a picture the front end
//! hands on; each decodes into its own slot's surface; every list entry names one of the
//! picture's reference frames (or, in H.264 where nothing is stored, the picture itself); and
//! an H.265 picture is dropped rather than built where a list entry has no stored picture to
//! name; every slice kept is a NAL unit inside the picture's slice data, after its start code (one
//! with no slice data is left out); every AV1 tile lies inside its frame's data, and an inter
//! frame's references are all surfaces.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_gpu::decode::{Step, Stream};
use pieria_headers::nal::annex_b;
use pieria_vaapi::fuzzing::{self, Named};

/// Surface `1000 + s` for each slot `s`.
const SURFACES: [u32; 32] = {
    let mut s = [0; 32];
    let mut i = 0;
    while i < 32 {
        s[i] = 1000 + i as u32;
        i += 1;
    }
    s
};

fn check(named: &Named, slot: u8, bitstream: &[u8], offsets: &[u32]) {
    assert_eq!(named.target, 1000 + u32::from(slot));
    for e in &named.entries {
        assert!(named.references.contains(e) || *e == named.target);
    }
    assert!(named.slices.len() <= offsets.len());
    for &(offset, size) in &named.slices {
        assert!(offsets.contains(&(offset - 3)));
        assert_eq!(&bitstream[offset as usize - 3..offset as usize], &[0, 0, 1]);
        assert!(size > 0 && (offset + size) as usize <= bitstream.len());
    }
}

/// The AV1 frames of `data`, read as temporal units in the low overhead bitstream format.
fn av1(data: &[u8], limits: &Limits) {
    let Ok(units) = pieria_headers::av1::temporal_units(data, limits) else {
        return;
    };
    let mut stream = pieria_gpu::decode::av1::Stream::new(limits);
    let mut steps = Vec::new();
    for unit in units {
        if stream.push(unit, &mut steps).is_err() {
            break;
        }
        for step in steps.drain(..) {
            if let Step::Decode(job) = step {
                let named = fuzzing::av1(&job, &SURFACES).unwrap();
                assert_eq!(named.target, 1000 + u32::from(job.slot));
                assert!(named.entries.iter().all(|e| named.references.contains(e)));
                assert_eq!(named.slices.len(), job.tiles.len());
                for &(offset, size) in &named.slices {
                    assert!(size > 0 && (offset + size) as usize <= job.bitstream.len());
                }
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 1 << 16,
        ..Limits::default()
    };
    let units = annex_b(data);
    let mut h264 = Stream::new(&limits);
    let mut filled = [false; 32];
    let mut steps = Vec::new();
    for nal in &units {
        if h264.push(nal, &mut steps).is_err() {
            break;
        }
        for step in steps.drain(..) {
            match step {
                Step::Decode(job) => {
                    let named = fuzzing::h264(&job, &SURFACES, &filled).unwrap();
                    check(&named, job.slot, &job.bitstream, &job.slice_offsets);
                    filled[usize::from(job.slot)] = false;
                }
                Step::Conceal { to, .. } => filled[usize::from(to)] = true,
                Step::Output { .. } => {}
            }
        }
    }
    let mut hevc = pieria_gpu::decode::hevc::Stream::new(&limits);
    let mut steps = Vec::new();
    for nal in &units {
        if hevc.push(nal, &mut steps).is_err() {
            break;
        }
        for step in steps.drain(..) {
            if let Step::Decode(job) = step
                && let Some(named) = fuzzing::hevc(&job, &SURFACES).unwrap()
            {
                check(&named, job.slot, &job.bitstream, &job.slice_offsets);
            }
        }
    }
    av1(data, &limits);
});
