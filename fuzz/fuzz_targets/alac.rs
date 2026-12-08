//! Reads any bytes as ALAC: a cookie, then frames, each after a two-byte length, decoded by one
//! decoder in turn. Where the bytes don't start with a cookie Pieria takes, a 16-bit stereo one
//! of short frames is used. Nothing panics, and every frame that decodes holds the setup's
//! channels, no more samples than its frame length, and samples within its bit depth. Decoding
//! the same frames on several threads gives every frame, or its error, exactly as one decoder
//! does.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_alac::{Block, Config, Decoder, decode_threaded};
use pieria_core::{Error, Limits, Threads};

/// A 16-bit stereo cookie of 64-sample frames, as the encoders write it but for the length.
const FALLBACK: [u8; 24] = [
    0, 0, 0, 64, 0, 16, 40, 10, 14, 2, 0, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xAC, 0x44,
];

/// A frame as decoded: its length and samples, or its error.
fn seen(decoded: Result<Block<'_>, Error>) -> Result<(usize, Vec<i32>), Error> {
    decoded.map(|b| (b.len, b.samples.to_vec()))
}

fuzz_target!(|data: &[u8]| {
    let (config, mut rest) = match data.get(..24).map(Config::parse) {
        Some(Ok(config)) => (config, data.get(24..).unwrap_or_default()),
        _ => match Config::parse(&FALLBACK) {
            Ok(config) => (config, data),
            Err(_) => return,
        },
    };
    let mut decoder = Decoder::new(config, Limits::default());
    let (mut frames, mut one) = (Vec::new(), Vec::new());
    for _ in 0..64 {
        let Some((&[a, b], tail)) = rest.split_first_chunk::<2>() else {
            break;
        };
        let len = usize::from(u16::from_be_bytes([a, b])).min(tail.len());
        let (frame, after) = tail.split_at(len);
        rest = after;
        frames.push(frame.to_vec());
        let decoded = decoder.decode(frame);
        one.push(seen(decoded.clone()));
        let Ok(block) = decoded else {
            continue;
        };
        assert_eq!(block.channels, config.channels);
        assert_eq!(block.bits_per_sample, config.bit_depth);
        assert!(block.len > 0 && block.len <= config.frame_length as usize);
        assert_eq!(block.samples.len(), block.len * usize::from(block.channels));
        let top = 1i64 << (block.bits_per_sample - 1);
        assert!(block.samples.iter().all(|&s| (-top..top).contains(&i64::from(s))));
    }
    let threads = Threads::new(2 + data.len() % 3);
    let mut many = Vec::new();
    let read = |send: &mut dyn FnMut(Vec<u8>) -> bool| {
        for frame in &frames {
            if !send(frame.clone()) {
                break;
            }
        }
        Ok(())
    };
    decode_threaded(threads, config, Limits::default(), read, |decoded| {
        many.push(seen(decoded));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert!(one == many, "a frame differs on several threads");
});
