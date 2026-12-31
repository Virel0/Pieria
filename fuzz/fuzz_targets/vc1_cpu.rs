//! Decodes any bytes as a VC-1 stream on the processor (`pieria_vc1::Decoder`): a file of
//! annex L's layout (its sequence layer, then each frame after its eight-byte header), or else
//! a byte stream of start codes, each unit pushed in turn. Nothing panics or hangs; every
//! picture handed on has planes of its size, no larger than the limits let a frame be; and no
//! more pictures come out than the stream has units. Small limits keep each frame small, so
//! the memory a stream can take is bounded by them times the few frames the decoder keeps.
//! Decoding the same bytes on worker threads gives the same pictures and the same counts.

#![no_main]

use libfuzzer_sys::fuzz_target;
use std::hash::{DefaultHasher, Hash, Hasher};

use pieria_core::{Limits, Threads};
use pieria_headers::{nal, vc1};
use pieria_vc1::{Stats, decode_threaded};

/// The units of `data` as the decoder takes them.
fn units(data: &[u8]) -> Vec<&[u8]> {
    let layer = vc1::parse_sequence_layer(data);
    if !matches!(layer, Ok(l) if matches!(l.struct_c, vc1::StructC::SimpleMain(_))) {
        return nal::annex_b(data);
    }
    let (first, mut rest) = data.split_at(36);
    let mut out = vec![first];
    while let Some(header) = rest.first_chunk::<8>() {
        let size = (u32::from_le_bytes([header[0], header[1], header[2], header[3]]) & 0xFF_FFFF)
            as usize;
        let after = &rest[8..];
        let (frame, after) = after.split_at(size.min(after.len()));
        out.push(frame);
        rest = after;
    }
    out
}

/// What decoding a stream gave: each picture's size and a hash of its samples, the counts,
/// and whether the stream was refused.
type Decoded = (Vec<((u32, u32), u64)>, Stats, bool);

/// Decodes `units` on `threads` threads.
fn decode(units: &[&[u8]], threads: usize) -> Decoded {
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 1 << 16,
        ..Limits::default()
    };
    let mut pictures = Vec::new();
    let decoded = decode_threaded(Threads::new(threads), limits, |d| {
        let mut sink = |p: &pieria_vc1::Picture<'_>| {
            let mut hasher = DefaultHasher::new();
            for plane in 0..3 {
                let (w, h) = p.plane_size(plane);
                let mut lines = 0;
                for line in p.lines(plane) {
                    assert_eq!(line.len(), w, "a line of another length than its plane");
                    line.hash(&mut hasher);
                    lines += 1;
                }
                assert_eq!(lines, h, "a plane of another height than its picture");
            }
            let bytes = u64::from(p.size.0) * u64::from(p.size.1);
            assert!(bytes <= 1 << 20, "a picture larger than the limits allow");
            pictures.push((p.size, hasher.finish()));
        };
        let pushed = units.iter().all(|unit| d.push(unit, &mut sink).is_ok());
        let refused = !pushed || d.finish(&mut sink).is_err();
        (d.stats(), refused)
    });
    let (stats, refused) = decoded.expect("the threads start");
    (pictures, stats, refused)
}

fuzz_target!(|data: &[u8]| {
    let units = units(data);
    let one = decode(&units, 1);
    assert!(one.0.len() <= units.len(), "more pictures than units");
    assert_eq!(one.1.frames, one.0.len() as u64);
    // Worker threads are started for one input in eight: starting them takes far longer
    // than decoding these small streams.
    if data.first().is_some_and(|b| b % 8 == 3) {
        assert_eq!(one, decode(&units, 3), "threads changed what a stream decodes to");
    }
});
