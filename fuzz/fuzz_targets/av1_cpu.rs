//! Decodes any bytes as an AV1 stream on the processor (`pieria_av1dec::Decoder`): split into
//! temporal units at their delimiters, each pushed in turn, then the end of the stream.
//! Nothing panics or hangs; every frame handed on holds exactly an NV12 or P010 picture of its
//! size, no larger than the limits let a picture be; no more frames come out than the stream
//! showed; and a refusal stops the stream, as it stops a decoder. Small limits keep each
//! frame's planes and grids small, so the memory a stream can take is bounded by them times
//! the nine frames the decoder keeps. Decoding the same bytes twice gives the same frames and
//! the same stats.

#![no_main]

use libfuzzer_sys::fuzz_target;
use std::hash::{DefaultHasher, Hash, Hasher};

use pieria_av1dec::{Decoder, Frame, Stats};
use pieria_core::Limits;
use pieria_headers::av1::temporal_units;

/// What decoding `data` gave: each frame's size and a hash of its samples, the stats, and
/// whether the stream was refused.
fn decode(data: &[u8]) -> (Vec<([u32; 2], u64)>, Stats, bool) {
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 1 << 16,
        ..Limits::default()
    };
    let mut d = Decoder::new(&limits);
    let mut frames = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        let (w, h) = (f.size[0] as usize, f.size[1] as usize);
        let bytes = if f.bit_depth > 8 { 2 } else { 1 };
        assert!(w > 0 && h > 0 && bytes * w * h <= 1 << 20);
        assert_eq!(f.data.len(), bytes * (w * h + 2 * w.div_ceil(2) * h.div_ceil(2)));
        let mut hash = DefaultHasher::new();
        f.data.hash(&mut hash);
        frames.push((f.size, hash.finish()));
        Ok(())
    };
    let mut refused = false;
    // Bytes that don't split into units are one unit, which the decoder drops or decodes.
    let units = temporal_units(data, &limits).unwrap_or_else(|_| vec![data]);
    for unit in units {
        if d.push(unit, &mut sink).is_err() {
            refused = true;
            break;
        }
    }
    if !refused {
        let _ = d.finish(&mut sink);
    }
    let stats = d.stats();
    assert_eq!(stats.frames, frames.len() as u64);
    (frames, stats, refused)
}

fuzz_target!(|data: &[u8]| {
    let once = decode(data);
    let again = decode(data);
    assert_eq!(once, again);
});
