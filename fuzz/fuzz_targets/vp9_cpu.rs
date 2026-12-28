//! Decodes any bytes as a VP9 stream on the processor (`pieria_vp9::Decoder`): an IVF file's
//! chunks, or else chunks of the lengths their first two bytes give (little endian), each
//! pushed in turn. Nothing panics or hangs; every frame handed on holds exactly an NV12
//! picture of its size, or its 16-bit kind, no larger than the limits let a picture be; no
//! more frames come out than the stream showed; and a refusal stops the stream, as it stops
//! a decoder. Small limits keep each frame's planes, grid and coefficients small, so the
//! memory a stream can take is bounded by them times the nine frames the decoder keeps.
//! Decoding the same bytes twice gives the same frames and the same stats.

#![no_main]

use libfuzzer_sys::fuzz_target;
use std::hash::{DefaultHasher, Hash, Hasher};

use pieria_core::Limits;
use pieria_vp9::{Decoder, Frame, Stats};

/// The chunks of `data`.
fn chunks(data: &[u8]) -> Vec<&[u8]> {
    let ivf = data.starts_with(b"DKIF");
    let mut rest = if ivf { data.get(32..).unwrap_or_default() } else { data };
    let mut out = Vec::new();
    while !rest.is_empty() {
        let (size, skip) = if ivf {
            let size = rest.first_chunk::<4>().map_or(0, |s| u32::from_le_bytes(*s) as usize);
            (size, 12)
        } else {
            let size = rest.first_chunk::<2>().map_or(0, |s| usize::from(u16::from_le_bytes(*s)));
            (size, 2)
        };
        let Some(after) = rest.get(skip..) else {
            break;
        };
        let (chunk, after) = after.split_at(size.min(after.len()));
        out.push(chunk);
        rest = after;
    }
    out
}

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
    for chunk in chunks(data) {
        if d.push(chunk, &mut sink).is_err() {
            refused = true;
            break;
        }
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
