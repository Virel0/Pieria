//! Reads any bytes as an MPEG-2 stream the way NVDEC's decoder does, after a sequence header for a
//! small interlaced picture where an odd first byte asks for one, so the fuzzer reaches pictures sooner.
//! Nothing panics, and every picture is one the driver can be handed, however damaged the stream: its
//! slices hold each of its macroblocks once, in order, each macroblock readable to its end and
//! predicted from inside its reference pictures; its parameters can be laid out; every surface it names
//! holds a frame, none being written but its own first field's; and no slot is put out before a frame
//! is in it, nor written while it is still to be put out.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_mpeg2::jobs::{self, Job, SLOTS, Step, Stream};

/// A sequence header for 64 by 48, its extension (Main profile, Main level, interlaced, 4:2:0) and
/// a group of pictures header.
const SEQUENCE: [u8; 30] = [
    0, 0, 1, 0xB3, 0x04, 0x00, 0x30, 0x13, 0xFF, 0xFF, 0xE0, 0x18, //
    0, 0, 1, 0xB5, 0x14, 0x82, 0x00, 0x01, 0x00, 0x00, //
    0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x40,
];

/// What a slot holds: nothing, a frame not put out yet, or one put out.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Nothing,
    Frame,
    Shown,
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 1 << 16,
        ..Limits::default()
    };
    let stream = match data {
        [first, rest @ ..] if first & 1 == 1 => [&SEQUENCE, rest].concat(),
        _ => data.to_vec(),
    };
    let mut reader = Stream::checked(&limits);
    let mut steps = Vec::new();
    let read = stream
        .chunks(97)
        .all(|piece| reader.push(piece, &mut steps).is_ok());
    if read {
        let _ = reader.finish(&mut steps);
    }
    let mut held = [Held::Nothing; SLOTS as usize];
    for step in steps {
        match step {
            Step::Decode(job) => check(&job, &mut held),
            Step::Output { slot, .. } => {
                let slot = &mut held[usize::from(slot)];
                assert_eq!(*slot, Held::Frame, "a frame put out twice, or none");
                *slot = Held::Shown;
            }
        }
    }
});

fn check(job: &Job, held: &mut [Held; SLOTS as usize]) {
    pieria_nvenc::nvdec::check_mpeg2(job).unwrap();
    assert!(jobs::whole(job), "a picture in part, or damaged");
    assert!(job.matrices.iter().flatten().all(|&weight| weight > 0));
    for slot in [job.forward, job.backward].into_iter().flatten() {
        assert!(held[usize::from(slot)] != Held::Nothing);
        assert!(slot != job.slot || job.second_field);
    }
    let slot = &mut held[usize::from(job.slot)];
    assert_eq!(job.second_field, *slot == Held::Frame, "a frame written over");
    *slot = Held::Frame;
}
