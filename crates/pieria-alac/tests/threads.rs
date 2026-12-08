//! Decoding on several threads gives what decoding frame by frame on one gives: the same frames
//! and the same errors in the same order, on every test file, on damaged copies of their frames,
//! and when the caller or the reading stops partway.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_alac::{Block, Config, Decoder, decode_threaded};
use pieria_core::{Error, Limits, Threads};

/// A frame as the callback saw it: its shape and samples, or its error.
type Seen = Result<(u32, u8, u8, usize, Vec<i32>), Error>;

fn seen(result: Result<Block<'_>, Error>) -> Seen {
    result.map(|b| {
        (
            b.sample_rate,
            b.bits_per_sample,
            b.channels,
            b.len,
            b.samples.to_vec(),
        )
    })
}

/// A test file's ALAC setup and frames, as an MP4 or Matroska track holds them.
fn frames(name: &str) -> (Config, Vec<Vec<u8>>) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let mut frames = Vec::new();
    if name.ends_with(".mka") {
        let mkv = pieria_mkv::read(&file, &limits).unwrap();
        let track = &mkv.tracks[0];
        pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |f| {
            frames.push(f.data);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        return (Config::parse(&track.codec_private).unwrap(), frames);
    }
    let movie = pieria_mp4::read(&file, &limits).unwrap();
    let track = &movie.tracks[0];
    let config = Config::from_atom(track.entries[0].atom(b"alac").unwrap()).unwrap();
    pieria_mp4::each_sample(&file, &movie, &[track.id], None, &limits, |s| {
        frames.push(s.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (config, frames)
}

/// Every file's frames, each followed by damaged copies: cut short, and with a byte changed.
fn damaged(frames: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    for (i, frame) in frames.iter().enumerate() {
        all.push(frame.clone());
        all.push(frame[..frame.len() / 2].to_vec());
        let mut changed = frame.clone();
        let at = (i * 7919) % changed.len();
        changed[at] ^= 0x5A;
        all.push(changed);
    }
    all
}

/// What `decode_threaded` on `threads` threads hands `each` for `frames`, stopping after
/// `stop` frames, with `read` failing after `fail` frames where given; and how it ended.
fn threaded(
    config: Config,
    frames: &[Vec<u8>],
    threads: usize,
    stop: usize,
    fail: Option<usize>,
) -> (Vec<Seen>, Result<(), Error>) {
    let mut got = Vec::new();
    let read = |send: &mut dyn FnMut(Vec<u8>) -> bool| {
        for (i, frame) in frames.iter().enumerate() {
            if fail == Some(i) {
                return Err(Error::Truncated { at: i as u64 });
            }
            if !send(frame.clone()) {
                break;
            }
        }
        Ok(())
    };
    let ended = decode_threaded(
        Threads::new(threads),
        config,
        Limits::default(),
        read,
        |result| {
            got.push(seen(result));
            Ok(if got.len() >= stop {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            })
        },
    );
    (got, ended)
}

const FILES: [&str; 13] = [
    "ff-mono16.m4a",
    "ff-stereo24.m4a",
    "ff-escaped.m4a",
    "ff-surround.m4a",
    "ff.mka",
    "at-stereo16.m4a",
    "af-clicks.m4a",
    "af-stereo20.m4a",
    "af-stereo24.m4a",
    "af-stereo32.m4a",
    "af-surround.m4a",
    "ff-wide.m4a",
    "af-frames352.m4a",
];

#[test]
fn every_thread_count_gives_each_frame_as_the_decoder_does() {
    for name in FILES {
        let (config, frames) = frames(name);
        let frames = damaged(&frames);
        let mut decoder = Decoder::new(config, Limits::default());
        let one: Vec<Seen> = frames.iter().map(|f| seen(decoder.decode(f))).collect();
        assert!(one.iter().any(Result::is_ok), "{name}");
        assert!(one.iter().any(Result::is_err), "{name}");
        for threads in 1..=5 {
            let (got, ended) = threaded(config, &frames, threads, usize::MAX, None);
            assert_eq!(ended, Ok(()), "{name}, {threads} threads");
            assert!(got == one, "{name}, {threads} threads");
        }
    }
}

#[test]
fn stopping_and_failing_end_where_one_thread_does() {
    let (config, frames) = frames("ff-mono16.m4a");
    let frames = damaged(&frames);
    let mut decoder = Decoder::new(config, Limits::default());
    let one: Vec<Seen> = frames.iter().map(|f| seen(decoder.decode(f))).collect();
    for threads in 1..=4 {
        for stop in [1, 2, frames.len() - 1] {
            let (got, ended) = threaded(config, &frames, threads, stop, None);
            assert_eq!(ended, Ok(()));
            assert!(got == one[..stop], "{threads} threads, stop {stop}");
        }
        for fail in [0, 1, frames.len() - 1] {
            let (got, ended) = threaded(config, &frames, threads, usize::MAX, Some(fail));
            assert_eq!(ended, Err(Error::Truncated { at: fail as u64 }));
            assert!(got == one[..fail], "{threads} threads, fail {fail}");
        }
        // The caller's error ends it, after the frames before.
        let mut calls = 0;
        let ended = decode_threaded(
            Threads::new(threads),
            config,
            Limits::default(),
            |send| {
                for frame in &frames {
                    if !send(frame.clone()) {
                        break;
                    }
                }
                Ok(())
            },
            |_| {
                calls += 1;
                if calls == 3 {
                    return Err(Error::Thread);
                }
                Ok(ControlFlow::Continue(()))
            },
        );
        assert_eq!((ended, calls), (Err(Error::Thread), 3));
    }
}

#[test]
fn empty_frames_decode_as_the_decoder_decodes_them() {
    // The workers take a run's frames from one buffer, split where each ends: an empty frame
    // first, in the middle, last, or two together, is still a frame of its own.
    let (config, frames) = frames("ff-stereo24.m4a");
    let empty = Vec::new();
    let mut with_empty = vec![empty.clone()];
    for (i, frame) in frames.iter().enumerate() {
        with_empty.push(frame.clone());
        if i % 5 == 2 {
            with_empty.push(empty.clone());
        }
        if i % 11 == 4 {
            with_empty.extend([empty.clone(), empty.clone()]);
        }
    }
    with_empty.push(empty);
    let mut decoder = Decoder::new(config, Limits::default());
    let one: Vec<Seen> = with_empty.iter().map(|f| seen(decoder.decode(f))).collect();
    assert!(one.iter().any(Result::is_ok));
    assert!(one.iter().any(Result::is_err));
    for threads in 1..=4 {
        let (got, ended) = threaded(config, &with_empty, threads, usize::MAX, None);
        assert_eq!(ended, Ok(()), "{threads} threads");
        assert!(got == one, "{threads} threads");
    }
}
