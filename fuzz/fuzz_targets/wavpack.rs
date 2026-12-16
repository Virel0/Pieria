//! Reads any bytes as WavPack: as a WavPack file, on one thread and on two, as a hybrid file
//! and its correction file (the bytes split where the first byte says), and as Matroska blocks
//! of a WavPack track (the first two bytes the track's version), each with a BlockAdditional of
//! correction blocks (each block split where its first byte says). Nothing panics, every frame
//! holds its channels' samples, integers within their bit depth, and the threads give the same
//! frames as one.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::{Limits, Source, Threads};
use pieria_wavpack::{
    Decoder, Frame, MatroskaCorrections, Samples, each_frame, each_frame_corrected,
    each_frame_threaded, each_frame_threaded_corrected, matroska_blocks,
};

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

/// A frame's samples per channel.
fn length(frame: &Frame<'_>) -> usize {
    match frame.samples {
        Samples::Int(b) => b.len,
        Samples::Float(b) => b.len,
    }
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let mut lengths = Vec::new();
    let one = each_frame(data, &limits, |frame| {
        check(frame);
        lengths.push(length(frame));
        Ok(ControlFlow::Continue(()))
    });
    let mut threaded = Vec::new();
    let two = each_frame_threaded(data, &limits, Threads::new(2), |frame| {
        threaded.push(length(frame));
        Ok(ControlFlow::Continue(()))
    });
    assert_eq!(one.is_ok(), two.is_ok());
    assert_eq!(lengths, threaded);
    if let Some((&cut, rest)) = data.split_first() {
        let at = rest.len() * usize::from(cut) / 256;
        let (main, correction) = rest.split_at(at);
        let correction = correction.to_vec();
        let wvc = Some(&correction as &(dyn Source + Sync));
        let mut lengths = Vec::new();
        let one = each_frame_corrected(main, wvc, &limits, |frame| {
            check(frame);
            lengths.push(length(frame));
            Ok(ControlFlow::Continue(()))
        });
        let mut threaded = Vec::new();
        let two = each_frame_threaded_corrected(main, wvc, &limits, Threads::new(2), |frame| {
            threaded.push(length(frame));
            Ok(ControlFlow::Continue(()))
        });
        assert_eq!(one.is_ok(), two.is_ok());
        assert_eq!(lengths, threaded);
    }
    let Some((&[a, b], rest)) = data.split_first_chunk::<2>() else {
        return;
    };
    let mut decoder = Decoder::new(limits);
    for packet in rest.chunks(4096).take(16) {
        // The packet's first byte says where its block ends and its BlockAdditional starts.
        let (packet, addition) = match packet.split_first() {
            Some((&cut, rest)) => rest.split_at(rest.len() * usize::from(cut) / 256),
            None => (packet, &[][..]),
        };
        let mut corrections = MatroskaCorrections::new(addition);
        for block in matroska_blocks(packet, u16::from_le_bytes([a, b])) {
            let Ok((header, body)) = block else {
                break;
            };
            let paired = corrections.paired(&header);
            if let Some((c, data)) = paired {
                assert_eq!((c.flags, c.samples), (header.flags, header.samples));
                assert_eq!(c.size, 32 + data.len());
            }
            if let Ok(Some(frame)) = decoder.block_corrected(&header, body, paired) {
                check(&frame);
            }
        }
    }
});
