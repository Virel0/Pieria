//! Decodes any bytes as an AV1 stream on one thread and on two to six, through
//! `pieria_av1dec::decode_threaded`, and checks that every thread count gives the same frames,
//! the same stats and the same error at the same place, also where the sink fails at one of
//! the frames. The input's length chooses the count and where the sink fails, so that a stream
//! is an input as it is.

#![no_main]

use libfuzzer_sys::fuzz_target;
use std::hash::{DefaultHasher, Hash, Hasher};

use pieria_av1dec::{DecodeError, Decoder, Frame, Stats, decode_threaded};
use pieria_core::{Limits, Threads};
use pieria_headers::av1::temporal_units;

/// Each frame's size, place, tag and a hash of its samples, how decoding ended, and the stats.
type Seen = (
    Vec<([u32; 2], i32, Option<u64>, u64)>,
    Result<(), DecodeError>,
    Stats,
);

fn decode(units: &[&[u8]], limits: Limits, threads: usize, fail_at: Option<usize>) -> Seen {
    let body = |d: &mut Decoder| {
        let mut frames = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            if fail_at == Some(frames.len()) {
                return Err(std::io::ErrorKind::StorageFull.into());
            }
            let mut hash = DefaultHasher::new();
            f.data.hash(&mut hash);
            frames.push((f.size, f.order, f.tag, hash.finish()));
            Ok(())
        };
        let mut ended = Ok(());
        for (i, unit) in units.iter().enumerate() {
            d.set_tag(Some(i as u64));
            ended = d.push(unit, &mut sink);
            if ended.is_err() {
                break;
            }
        }
        if ended.is_ok() {
            ended = d.finish(&mut sink);
        }
        let stats = d.stats();
        (frames, ended, stats)
    };
    decode_threaded(Threads::new(threads), limits, body).unwrap()
}

fuzz_target!(|data: &[u8]| {
    // As small as the `av1_cpu` target's, for the same reason.
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 1 << 16,
        ..Limits::default()
    };
    // Bytes that don't split into units are one unit, which the decoder drops or decodes.
    let units = temporal_units(data, &limits).unwrap_or_else(|_| vec![data]);
    let threads = 2 + data.len() % 5;
    let fail_at = (data.len() % 3 == 0).then_some(data.len() / 15 % 4);
    let one = decode(&units, limits, 1, fail_at);
    let many = decode(&units, limits, threads, fail_at);
    assert_eq!(one, many, "{threads} threads, failing at {fail_at:?}");
});
