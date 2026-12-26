//! Decodes any bytes as an H.264 stream on the processor (`pieria_h264::Decoder`): split into NAL
//! units by start codes, each pushed in turn, then the end of the stream. Nothing panics or hangs;
//! every frame handed on holds exactly a picture of its size, NV12 at 8 bits a sample and P010
//! at 9 and 10, no larger than the limits let a picture be; no more frames come out than pictures
//! were decoded; and a refusal stops the stream, as it stops a decoder. Small limits keep each
//! picture's planes and grids small, so the memory a stream can take is bounded by them times the
//! 18 pictures the decoder keeps. The same bytes decoded with pictures on three worker threads
//! give the same frames, the same stats and the same refusal as on one.

#![no_main]

use libfuzzer_sys::fuzz_target;
use std::hash::{DefaultHasher, Hash, Hasher};

use pieria_core::{Limits, Threads};
use pieria_h264::{Frame, Stats, decode_threaded};
use pieria_headers::nal::annex_b;

/// What decoding `data` on `threads` threads gave: each frame's size and a hash of its samples,
/// the stats, and whether the stream was refused.
fn decode(data: &[u8], threads: usize) -> (Vec<([u32; 2], u64)>, Stats, bool) {
    let limits = Limits {
        max_allocation: 1 << 18,
        max_elements: 1 << 14,
        ..Limits::default()
    };
    let run = decode_threaded(Threads::new(threads), limits, |d| {
        let mut frames = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            let (w, h) = (f.size[0] as usize, f.size[1] as usize);
            assert!(w > 0 && h > 0 && w * h <= 1 << 18);
            assert!(matches!(f.bit_depth, 8..=10));
            let bytes = if f.bit_depth > 8 { 2 } else { 1 };
            let samples = w * h + 2 * w.div_ceil(2) * h.div_ceil(2);
            assert_eq!(f.data.len(), samples * bytes);
            let mut hash = DefaultHasher::new();
            f.data.hash(&mut hash);
            frames.push((f.size, hash.finish()));
            Ok(())
        };
        let mut refused = false;
        for nal in annex_b(data) {
            if d.push(nal, &mut sink).is_err() {
                refused = true;
                break;
            }
        }
        if !refused {
            let _ = d.finish(&mut sink);
        }
        let stats = d.stats();
        assert!(stats.frames <= stats.pictures);
        assert_eq!(stats.frames, frames.len() as u64);
        (frames, stats, refused)
    });
    run.expect("the threads start and stop")
}

fuzz_target!(|data: &[u8]| {
    let one = decode(data, 1);
    let three = decode(data, 3);
    assert_eq!(one, three);
});
