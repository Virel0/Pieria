//! Any bytes as a file, through `pieria-audio` on one thread and on three: both give the same
//! blocks with the same speakers in the same order, and the same result. Files whose decoders
//! split their work over the job's threads (FLAC, WavPack, Ogg's Vorbis, Opus and FLAC, ALAC in
//! MP4 and Matroska) take the threaded paths; the rest take the same path either way.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_audio::{Audio, Decoded, each_block, each_block_threaded};
use pieria_core::{Error, Limits, Threads};

/// A block as the caller saw it: its rate, depth (none for floats), samples as bits, speakers.
type Seen = (u32, Option<u8>, Vec<u32>, Vec<u32>);

fn decode(data: &[u8], limits: &Limits, threads: usize) -> (Vec<Seen>, Result<Decoded, Error>) {
    let mut seen = Vec::new();
    let mut each = |audio: &Audio<'_>, speakers: &[u32]| {
        seen.push(match audio {
            Audio::Int(b) => (
                b.sample_rate,
                Some(b.bits_per_sample),
                b.samples.iter().map(|&s| s as u32).collect(),
                speakers.to_vec(),
            ),
            Audio::Float(b) => (
                b.sample_rate,
                None,
                b.samples.iter().map(|s| s.to_bits()).collect(),
                speakers.to_vec(),
            ),
        });
        Ok(if seen.len() < 2000 {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    };
    let result = if threads == 1 {
        each_block(data, None, limits, &mut each)
    } else {
        each_block_threaded(data, None, limits, Threads::new(threads), &mut each)
    };
    (seen, result)
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 22,
        max_elements: 1 << 14,
        ..Limits::default()
    };
    let one = decode(data, &limits, 1);
    let three = decode(data, &limits, 3);
    assert_eq!(one.1, three.1);
    assert!(one.0 == three.0, "blocks differ");
});
