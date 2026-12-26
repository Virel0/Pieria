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

use pieria_audio::{
    Audio, Decoded, each_block, each_block_from, each_block_from_ahead, each_block_threaded,
    each_block_with_codec,
};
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

#[test]
fn the_codec_comes_once_before_the_first_block_on_any_number_of_threads() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files/opus-255-four.opus");
    let file = std::fs::File::open(path).unwrap();
    for threads in [1, 2] {
        // What came, in order: the codec, or a block's speakers.
        let calls = std::cell::RefCell::new(Vec::new());
        each_block_with_codec(
            &file,
            None,
            &Limits::default(),
            Threads::new(threads),
            |codec| calls.borrow_mut().push(Err(codec.clone())),
            |_, speakers| {
                calls.borrow_mut().push(Ok(speakers.to_vec()));
                Ok(ControlFlow::Continue(()))
            },
        )
        .unwrap();
        let calls = calls.take();
        assert_eq!(calls[0], Err(pieria_probe::Codec::Opus), "{threads}");
        assert!(calls[1..].iter().all(|c| *c == Ok(vec![0; 4])), "{threads}");
        assert!(calls.len() >= 2, "{threads}");
    }
}

/// Every block of `name` from `from_ns` with its position, and the result, decoded ahead or on
/// the calling thread, the caller stopping after `stop` blocks.
fn placed(
    name: &str,
    ahead: bool,
    from_ns: u64,
    stop: usize,
) -> (Vec<(Seen, i64)>, Result<Decoded, Error>) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    let mut blocks = Vec::new();
    let each = |audio: &Audio<'_>, speakers: &[u32], at: i64| {
        blocks.push((seen(audio, speakers), at));
        Ok(if blocks.len() < stop {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    };
    let limits = Limits::default();
    let result = if ahead {
        each_block_from_ahead(&file, None, &limits, from_ns, |_| {}, each)
    } else {
        each_block_from(&file, None, &limits, from_ns, |_| {}, each)
    };
    (blocks, result)
}

#[test]
fn every_file_decodes_ahead_from_a_time_with_the_same_positions() {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let mut moved = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        for (from_ns, stop) in [(0, usize::MAX), (3_500_000_000, usize::MAX), (0, 3)] {
            let here = placed(&name, false, from_ns, stop);
            let ahead = placed(&name, true, from_ns, stop);
            assert_eq!(here.1, ahead.1, "{name} from {from_ns}, {stop}");
            assert!(
                here.0 == ahead.0,
                "{name} from {from_ns}, {stop}: blocks differ"
            );
            moved += usize::from(here.0.first().is_some_and(|(_, at)| *at > 0));
        }
    }
    // Some files start midway, so positions other than a count from 0 were compared.
    assert!(moved >= 3, "{moved}");
}
