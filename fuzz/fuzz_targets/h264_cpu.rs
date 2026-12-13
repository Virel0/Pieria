//! Decodes any bytes as an H.264 stream on the processor (`pieria_h264::Decoder`): split into NAL
//! units by start codes, each pushed in turn, then the end of the stream. Nothing panics or hangs;
//! every frame handed on holds exactly an NV12 picture of its size, no larger than the limits
//! let a picture be; no more frames come out than pictures were decoded; and a refusal stops the
//! stream, as it stops a decoder. Small limits keep each picture's planes and grids small, so
//! the memory a stream can take is bounded by them times the 18 pictures the decoder keeps.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_h264::{Decoder, Frame};
use pieria_headers::nal::annex_b;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 18,
        max_elements: 1 << 14,
        ..Limits::default()
    };
    let mut d = Decoder::new(&limits);
    let mut frames = 0u64;
    let mut sink = |f: &Frame<'_>| {
        let (w, h) = (f.size[0] as usize, f.size[1] as usize);
        assert!(w > 0 && h > 0 && w * h <= 1 << 18);
        assert_eq!(f.data.len(), w * h + 2 * w.div_ceil(2) * h.div_ceil(2));
        frames += 1;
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
    assert_eq!(stats.frames, frames);
});
