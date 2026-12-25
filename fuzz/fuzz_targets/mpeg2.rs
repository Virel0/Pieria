//! Decodes any bytes as an MPEG-2 video elementary stream, after a sequence header for a small
//! interlaced 4:2:0 or 4:2:2 picture when the first byte asks for one, so the fuzzer reaches
//! pictures and slices sooner. Nothing panics; every frame's planes hold the lines and samples
//! its sequence's size gives, and carries the number of a piece already pushed; no more frames come out than pictures were decoded; and decoding
//! on two threads gives the same frames, counts and errors as on one.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::{Limits, Threads};
use pieria_mpeg2::{Decoder, Picture, decode_threaded};

/// Small limits, so large frames are refused quickly rather than allocated.
const LIMITS: Limits = Limits {
    max_allocation: 256 << 10,
    max_elements: 1 << 16,
    max_depth: 32,
};

/// A sequence header for 64 × 48 at 25 frames a second, its extension (Main profile, Main
/// level, interlaced, 4:2:0 or 4:2:2) and a group of pictures header.
fn sequence(four22: bool) -> Vec<u8> {
    let chroma = if four22 { 0x04 } else { 0x02 };
    vec![
        0, 0, 1, 0xB3, 0x04, 0x00, 0x30, 0x13, 0xFF, 0xFF, 0xE0, 0x18, //
        0, 0, 1, 0xB5, 0x14, 0x80 | chroma, 0x00, 0x01, 0x00, 0x00, //
        0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x40,
    ]
}

/// Checks a frame and folds it into `hash`.
fn frame(p: &Picture<'_>, pushed: u64, hash: &mut u64, frames: &mut u64) {
    let tag = p.tag.expect("every piece has a number");
    assert!(tag <= pushed, "a frame from bytes not pushed yet");
    *hash = hash.wrapping_mul(0x100_0000_01B3) ^ tag;
    for plane in 0..3 {
        let (w, h) = p.size(plane);
        let mut lines = 0;
        for line in p.lines(plane) {
            assert_eq!(line.len(), w, "a line of the wrong width");
            for &b in line {
                *hash = hash.wrapping_mul(0x100_0000_01B3) ^ u64::from(b);
            }
            lines += 1;
        }
        assert_eq!(lines, h, "a plane of the wrong height");
    }
    *frames += 1;
}

/// Decodes `data` in pieces on `d`: the frames' hash and count, the stats, and the error.
fn run(d: &mut Decoder, data: &[u8]) -> (u64, u64, pieria_mpeg2::Stats, Option<pieria_core::Error>) {
    let (mut hash, mut frames) = (0u64, 0u64);
    let mut error = None;
    let mut last = 0;
    for (n, piece) in (0..).zip(data.chunks(97)) {
        last = n;
        d.set_tag(Some(n));
        if let Err(e) = d.push(piece, &mut |p| frame(p, n, &mut hash, &mut frames)) {
            error = Some(e);
            break;
        }
    }
    if error.is_none() {
        error = d.finish(&mut |p| frame(p, last, &mut hash, &mut frames)).err();
    }
    let stats = d.stats();
    // Every frame holds one or two decoded pictures, the decoder repeating none.
    assert!(stats.frames <= stats.pictures, "more frames than pictures");
    assert_eq!(stats.frames, frames);
    (hash, frames, stats, error)
}

fuzz_target!(|data: &[u8]| {
    let Some((&choice, rest)) = data.split_first() else {
        return;
    };
    let mut stream = if choice & 1 == 1 { sequence(choice & 2 == 2) } else { Vec::new() };
    stream.extend_from_slice(rest);
    let one = run(&mut Decoder::new(LIMITS), &stream);
    if choice & 4 == 4 {
        let two = decode_threaded(Threads::new(2), LIMITS, |d| run(d, &stream));
        if let Ok(two) = two {
            assert_eq!(one, two, "two threads decoded otherwise than one");
        }
    }
});
