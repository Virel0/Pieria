//! Reads any bytes as an H.264 stream and as an H.265 stream the way the GPU decoders' front ends
//! do, then builds the VA-API buffers of every picture handed on to decode, as the VA-API decoder
//! does before a driver sees them. Building them never fails or panics for a picture the front end
//! hands on; each decodes into its own slot's surface; every list entry names one of the
//! picture's reference frames (or, in H.264 where nothing is stored, the picture itself); and
//! an H.265 picture is dropped rather than built where a list entry has no stored picture to
//! name; every slice kept is a NAL unit inside the picture's slice data, after its start code (one
//! with no slice data is left out).
//!
//! The same bytes are read as an MPEG-2 stream too, after a sequence header for a small interlaced
//! picture where the first byte asks for one, so the fuzzer reaches pictures sooner. Every picture
//! handed on names a surface that holds a frame for each reference its coding type has, never one
//! being written but its own first field's; its slices lie in order in its data, each after its
//! start code, and start every macroblock row at its left edge; no slot is put out before a frame
//! is in it, nor written while it is still to be put out.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_gpu::decode::{Step, Stream};
use pieria_headers::nal::annex_b;
use pieria_mpeg2::PictureType;
use pieria_mpeg2::jobs;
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

/// A sequence header for 64 by 48, its extension (Main profile, Main level, interlaced, 4:2:0) and
/// a group of pictures header.
const SEQUENCE: [u8; 30] = [
    0, 0, 1, 0xB3, 0x04, 0x00, 0x30, 0x13, 0xFF, 0xFF, 0xE0, 0x18, //
    0, 0, 1, 0xB5, 0x14, 0x82, 0x00, 0x01, 0x00, 0x00, //
    0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x40,
];

/// What a slot holds.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    Nothing,
    /// A frame not put out yet, and one put out.
    Frame,
    Shown,
}

fn mpeg2(data: &[u8], limits: &Limits) {
    let sequence = if data.first().is_some_and(|b| b & 1 == 1) {
        &SEQUENCE[..]
    } else {
        &[]
    };
    let stream = [sequence, data.get(1..).unwrap_or_default()].concat();
    let mut reader = jobs::Stream::new(limits);
    let mut steps = Vec::new();
    let mut failed = false;
    for piece in stream.chunks(97) {
        failed = reader.push(piece, &mut steps).is_err();
        if failed {
            break;
        }
    }
    if !failed {
        let _ = reader.finish(&mut steps);
    }
    let mut held = [Held::Nothing; jobs::SLOTS as usize];
    for step in steps {
        let job = match step {
            jobs::Step::Output { slot, .. } => {
                let slot = &mut held[usize::from(slot)];
                assert!(*slot == Held::Frame, "a frame put out twice, or none");
                *slot = Held::Shown;
                continue;
            }
            jobs::Step::Decode(job) => job,
        };
        let named = fuzzing::mpeg2(&job, &SURFACES[..held.len()]).unwrap();
        let used = [job.kind != PictureType::I, job.kind == PictureType::B];
        for (surface, used) in named.references.into_iter().zip(used) {
            assert_eq!(surface != u32::MAX, used);
            if used {
                let slot = (surface - 1000) as usize;
                assert!(
                    held[slot] != Held::Nothing,
                    "a surface nothing was decoded into"
                );
                assert!(slot != usize::from(job.slot) || job.second_field);
            }
        }
        let slot = &mut held[usize::from(job.slot)];
        assert_eq!(
            job.second_field,
            *slot == Held::Frame,
            "a frame written over"
        );
        *slot = Held::Frame;
        let mut end = 0;
        let mut row = None;
        for (s, &(offset, size, first)) in job.slices.iter().zip(&named.slices) {
            assert_eq!(offset, end, "slices apart, or over each other");
            end = offset + size;
            assert_eq!(&job.data[offset as usize..offset as usize + 3], &[0, 0, 1]);
            assert!(first < size * 8);
            assert!(s.column < job.sequence.coded_width() / 16);
            if row != Some(s.row) {
                assert_eq!((s.row, s.column), (row.map_or(0, |r| r + 1), 0));
            }
            row = Some(s.row);
        }
        assert_eq!(end as usize, job.data.len());
        let field = job.coding.structure != pieria_mpeg2::headers::Structure::Frame;
        let rows = job.sequence.coded_height() / if field { 32 } else { 16 };
        assert_eq!(row, Some(rows - 1), "rows no slice covers");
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
    mpeg2(data, &limits);
});
