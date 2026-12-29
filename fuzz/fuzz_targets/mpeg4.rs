//! Decodes any bytes as an MPEG-4 Part 2 video stream, after a layer header for small pictures with
//! the tools the first byte asks for, so the fuzzer reaches pictures and macroblocks sooner. Nothing
//! panics; every frame's planes hold the lines and samples its sequence's size gives, and carries
//! the number of a piece already pushed; no more frames come out than pictures were decoded; and
//! decoding on two threads gives the same frames, counts and errors as on one.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::{Limits, Threads};
use pieria_mpeg4::{Decoder, Picture, decode_threaded};

/// Small limits, so large frames are refused quickly rather than allocated.
const LIMITS: Limits = Limits {
    max_allocation: 256 << 10,
    max_elements: 1 << 10,
    max_depth: 32,
};

/// Bits, most significant first.
fn put(bits: &mut Vec<u8>, n: u32, v: u32) {
    bits.extend((0..n).rev().map(|i| (v >> i & 1) as u8));
}

/// A layer header for 40 × 24, which is no whole number of macroblocks, 25 ticks a second, and
/// `tools`: bit by bit interlaced, weighted, quarter samples, packets, packets in parts, and global
/// motion by up to three points.
fn layer(tools: u8) -> Vec<u8> {
    let tool = |i: u8| u32::from(tools >> i & 1);
    let mut b = Vec::new();
    // The object type and version, a square sample, no control parameters, a rectangle, the ticks.
    put(&mut b, 9, 17);
    put(&mut b, 8, 1 << 7 | 2 << 3 | 1);
    put(&mut b, 7, 1 << 3);
    put(&mut b, 18, 1 << 17 | 25 << 1 | 1);
    put(&mut b, 2, 1);
    put(&mut b, 14, 40 << 1 | 1);
    put(&mut b, 14, 24 << 1 | 1);
    // Packets in parts aren't taken with interlaced pictures.
    let parts = tool(4) & !tool(0);
    put(&mut b, 2, tool(0) << 1 | 1);
    if tool(5) == 1 {
        put(&mut b, 2, 2);
        put(&mut b, 6, u32::from(tools >> 6));
        put(&mut b, 3, tool(1) << 2 | tool(2) << 1);
    } else {
        put(&mut b, 2, 0);
    }
    put(&mut b, 2, tool(1));
    if tool(1) == 1 {
        put(&mut b, 2, 0);
    }
    put(&mut b, 2, tool(2) << 1 | 1);
    put(&mut b, 2, (1 - tool(3)) << 1 | parts);
    if parts == 1 {
        put(&mut b, 1, 0);
    }
    put(&mut b, 3, 0);
    // A 0 and then 1s to the byte's end.
    b.push(0);
    while b.len() % 8 != 0 {
        b.push(1);
    }
    let bytes = b.chunks(8).map(|c| c.iter().fold(0, |v, b| v << 1 | b));
    [0, 0, 1, 0x20].into_iter().chain(bytes).collect()
}

/// Checks a frame and folds it into `hash`.
fn frame(p: &Picture<'_>, pushed: u64, hash: &mut u64, frames: &mut u64) {
    let tag = p.tag.expect("every piece has a number");
    assert!(tag <= pushed, "a frame from bytes not pushed yet");
    let mut fold = |v: u64| *hash = hash.wrapping_mul(0x100_0000_01B3) ^ v;
    fold(tag);
    fold(p.time as u64);
    fold(p.concealed.into());
    for plane in 0..3 {
        let (w, h) = p.size(plane);
        let mut lines = 0;
        for line in p.lines(plane) {
            assert_eq!(line.len(), w, "a line of the wrong width");
            line.iter().for_each(|&b| fold(b.into()));
            lines += 1;
        }
        assert_eq!(lines, h, "a plane of the wrong height");
    }
    *frames += 1;
}

type Run = (u64, u64, pieria_mpeg4::Stats, Option<pieria_core::Error>);

/// Decodes `data` in pieces on `d`: the frames' hash and count, the stats, and the error.
fn run(d: &mut Decoder, data: &[u8]) -> Run {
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
    assert!(stats.frames <= stats.pictures, "more frames than pictures");
    assert_eq!(stats.frames, frames);
    (hash, frames, stats, error)
}

fuzz_target!(|data: &[u8]| {
    let Some((&tools, rest)) = data.split_first() else {
        return;
    };
    // The top two bits count points where there is global motion, and otherwise ask for two threads
    // and for no header.
    let global = tools & 32 == 32;
    let mut stream = if !global && tools & 128 == 128 { Vec::new() } else { layer(tools) };
    stream.extend_from_slice(rest);
    let one = run(&mut Decoder::new(LIMITS), &stream);
    if global || tools & 64 == 64 {
        let two = decode_threaded(Threads::new(2), LIMITS, |d| run(d, &stream));
        if let Ok(two) = two {
            assert_eq!(one, two, "two threads decoded otherwise than one");
        }
    }
});
