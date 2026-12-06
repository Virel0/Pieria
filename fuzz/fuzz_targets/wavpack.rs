//! Reads any bytes as WavPack: as a WavPack file, and as Matroska blocks of a WavPack track (the
//! first two bytes the track's version). Nothing panics, and every frame holds its channels'
//! samples, integers within their bit depth.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_wavpack::{Decoder, Frame, Samples, each_frame, matroska_blocks};

/// Checks what every frame promises.
fn check(frame: &Frame<'_>) {
    match frame.samples {
        Samples::Int(b) => {
            assert!(b.channels > 0 && b.len > 0);
            assert!(matches!(b.bits_per_sample, 8 | 16 | 24 | 32));
            assert_eq!(b.samples.len(), b.len * usize::from(b.channels));
            let top = 1i64 << (b.bits_per_sample - 1);
            assert!(b.samples.iter().all(|&s| (-top..top).contains(&i64::from(s))));
        }
        Samples::Float(b) => {
            assert!(b.channels > 0 && b.len > 0);
            assert_eq!(b.samples.len(), b.len * usize::from(b.channels));
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let _ = each_frame(data, &limits, |frame| {
        check(frame);
        Ok(ControlFlow::Continue(()))
    });
    let Some((&[a, b], rest)) = data.split_first_chunk::<2>() else {
        return;
    };
    let mut decoder = Decoder::new(limits);
    for packet in rest.chunks(4096).take(16) {
        for block in matroska_blocks(packet, u16::from_le_bytes([a, b])) {
            let Ok((header, body)) = block else {
                break;
            };
            if let Ok(Some(frame)) = decoder.block(&header, body) {
                check(&frame);
            }
        }
    }
});
