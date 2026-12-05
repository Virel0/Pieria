//! Decoding on a thread of its own gives what decoding on the calling thread gives: the same
//! blocks with the same speakers in the same order, and the same result, for every test file,
//! when the caller stops partway, and when the caller fails.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, Decoded, each_block, each_block_threaded};
use pieria_core::{Error, Limits, Threads};

/// A block as the caller saw it: its rate, depth (none for floats), samples as bits, speakers.
type Seen = (u32, Option<u8>, Vec<u32>, Vec<u32>);

fn seen(audio: &Audio<'_>, speakers: &[u32]) -> Seen {
    match audio {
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
    }
}

/// Every block of `name` and the result, on `threads` threads, the caller stopping after
/// `stop` blocks, or failing at block `fail`.
fn decode(
    name: &str,
    threads: usize,
    stop: usize,
    fail: usize,
) -> (Vec<Seen>, Result<Decoded, Error>) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    let mut blocks = Vec::new();
    let mut each = |audio: &Audio<'_>, speakers: &[u32]| {
        if blocks.len() == fail {
            return Err(Error::Invalid {
                at: 0,
                what: "the caller's own error",
            });
        }
        blocks.push(seen(audio, speakers));
        Ok(if blocks.len() < stop {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    };
    let limits = Limits::default();
    let result = if threads == 1 {
        each_block(&file, None, &limits, &mut each)
    } else {
        each_block_threaded(&file, None, &limits, Threads::new(threads), &mut each)
    };
    (blocks, result)
}

#[test]
fn every_file_decodes_the_same_with_decoding_on_its_own_thread() {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| !n.ends_with(".txt") && !n.ends_with(".sh"))
        .collect();
    names.sort();
    assert!(names.len() >= 25);
    for name in names {
        for (stop, fail) in [(usize::MAX, usize::MAX), (3, usize::MAX), (usize::MAX, 2)] {
            let one = decode(&name, 1, stop, fail);
            for threads in [2, 4] {
                let many = decode(&name, threads, stop, fail);
                assert_eq!(one.1, many.1, "{name}, {threads} threads, {stop} {fail}");
                assert!(one.0 == many.0, "{name}, {threads} threads: blocks differ");
            }
        }
    }
}
