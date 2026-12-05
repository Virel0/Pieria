//! Decoding on several threads gives what decoding on one gives, call for call: the same frames,
//! bit for bit, the same bytes taken and the same errors, on long streams joined from the test
//! files (so the layout, sample rate and codec change along the way), on damaged copies of
//! them, and when the reading thread hands over the wrong frames.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_ac3::{Decoder, Frame, Options, decode_threaded, frame_len};
use pieria_core::{Error, Threads};

/// What one call gave: the frame's samples as bits, its locations and the bytes it took, or
/// the error.
type Call = Result<(Vec<u32>, u16, usize), Error>;

fn seen(result: Result<(Frame<'_>, usize), Error>) -> Call {
    result.map(|(frame, len)| {
        let bits = frame.audio.samples.iter().map(|s| s.to_bits()).collect();
        (bits, frame.locations, len)
    })
}

/// Walks `data` as a raw stream: each call's place and the bytes from there on to `step`, on
/// by what a frame took, or after an error to the next sync word. Every call's result in order.
fn walk(data: &[u8], mut step: impl FnMut(u64, &[u8]) -> Call) -> Vec<Call> {
    let mut calls = Vec::new();
    let mut at = 0;
    while at + 1 < data.len() {
        let call = step(at as u64, &data[at..]);
        match &call {
            Ok((_, _, len)) => at += len,
            Err(Error::Truncated { .. }) => {
                calls.push(call);
                break;
            }
            Err(_) => {
                at += 1;
                while at + 1 < data.len() && data[at..at + 2] != [0x0b, 0x77] {
                    at += 1;
                }
            }
        }
        calls.push(call);
    }
    calls
}

/// The calls of a walk on one thread.
fn on_one(data: &[u8], options: Options) -> Vec<Call> {
    let mut decoder = Decoder::new(options);
    walk(data, |_, rest| seen(decoder.decode(rest)))
}

/// What the reading thread makes of a place and the bytes there: what to hand over, if
/// anything, and how far to go on; or nothing, to go on a byte.
type Split = Option<(Option<(u64, Vec<u8>)>, usize)>;

/// A reading thread's way of splitting a stream.
type Splitter = dyn Fn(u64, &[u8]) -> Split + Sync;

/// The calls of a walk on `threads` threads, the reading thread handing over what `split`
/// makes of each place and the bytes there.
fn on_many(
    data: &[u8],
    options: Options,
    threads: usize,
    split: impl Fn(u64, &[u8]) -> Split + Sync,
) -> Vec<Call> {
    let read = |send: &mut dyn FnMut(u64, Vec<u8>) -> bool| {
        let mut at = 0;
        while at + 1 < data.len() {
            let Some((handed, len)) = split(at as u64, &data[at..]) else {
                at += 1;
                continue;
            };
            if handed.is_some_and(|(place, bytes)| !send(place, bytes)) {
                break;
            }
            at += len;
        }
        Ok(())
    };
    decode_threaded(Threads::new(threads), options, read, |threaded| {
        walk(data, |place, rest| seen(threaded.decode(place, rest)))
    })
    .unwrap()
}

/// How the calling thread walks a raw stream, frame by frame.
fn frames(at: u64, rest: &[u8]) -> Split {
    let len = frame_len(rest).ok()?;
    Some((Some((at, rest[..len].to_vec())), len))
}

fn same(data: &[u8], options: Options, what: &str, counts: &[usize]) {
    let one = on_one(data, options);
    for &threads in counts {
        let many = on_many(data, options, threads, frames);
        assert_eq!(one.len(), many.len(), "{what}, {threads} threads");
        for (i, (a, b)) in one.iter().zip(&many).enumerate() {
            assert!(a == b, "{what}, {threads} threads: call {i} differs");
        }
    }
}

fn files(extension: &str) -> Vec<u8> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let mut names: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(extension))
        .collect();
    names.sort();
    names
        .iter()
        .flat_map(|n| std::fs::read(folder.join(n)).unwrap())
        .collect()
}

/// Every raw test file joined, AC-3 then E-AC-3, twice over: about 300 frames whose layouts,
/// sample rates and block counts change along the way.
fn joined() -> Vec<u8> {
    let one = [files(".ac3"), files(".eac3")].concat();
    one.repeat(2)
}

#[test]
fn a_long_stream_decodes_the_same_on_several_threads() {
    let data = joined();
    let calls = on_one(&data, Options::default());
    assert!(calls.iter().filter(|c| c.is_ok()).count() > 250);
    same(&data, Options::default(), "joined", &[2, 3, 8]);
    let other = Options {
        dynamic_range: 0.5,
        heavy_compression: true,
        dither: false,
    };
    same(&data, other, "joined, other options", &[4]);
}

#[test]
fn damaged_streams_decode_the_same_on_several_threads() {
    let data = [files(".ac3"), files(".eac3")].concat();
    let len = data.len();
    for i in 1..5 {
        let at = len * i / 5 + i;
        let mut flipped = data.clone();
        flipped[at] ^= 0x10;
        same(
            &flipped,
            Options::default(),
            &format!("byte {at} changed"),
            &[3],
        );
        let mut junk = data.clone();
        junk.splice(at..at, [0x0b, 0x77, 0x01, 0x02, 0x03, 0x0b, 0x77, 0x00]);
        same(&junk, Options::default(), &format!("junk at {at}"), &[3]);
        let mut gone = data.clone();
        gone.drain(at..at + 700);
        same(
            &gone,
            Options::default(),
            &format!("700 bytes gone at {at}"),
            &[3],
        );
        let mut again = data.clone();
        let copy = data[at..at + 3000].to_vec();
        again.splice(at..at, copy);
        same(
            &again,
            Options::default(),
            &format!("3000 bytes again at {at}"),
            &[3],
        );
    }
    same(&data[..len - 333], Options::default(), "cut short", &[3]);
}

#[test]
fn frames_the_reading_thread_gets_wrong_are_decoded_by_the_calling_thread() {
    let data = joined();
    let one = on_one(&data, Options::default());
    let wrong: [(&str, &Splitter); 4] = [
        // Every seventh frame left out, so the next can't follow from it.
        ("frames left out", &|at, rest| {
            let len = frame_len(rest).ok()?;
            let handed = (at % 7 != 0).then(|| (at, rest[..len].to_vec()));
            Some((handed, len))
        }),
        // Bytes that aren't what the calling thread finds there.
        ("other bytes", &|at, rest| {
            let len = frame_len(rest).ok()?;
            let mut bytes = rest[..len].to_vec();
            if at % 5 == 0 {
                bytes[len / 2] ^= 1;
            }
            Some((Some((at, bytes)), len))
        }),
        // Places one off.
        ("places one off", &|at, rest| {
            let len = frame_len(rest).ok()?;
            let place = at + u64::from(at % 3 == 0);
            Some((Some((place, rest[..len].to_vec())), len))
        }),
        // A frame and the one after it handed over as one.
        ("frames run together", &|at, rest| {
            let len = frame_len(rest).ok()?;
            let two = frame_len(&rest[len..]).map_or(len, |l| len + l);
            Some((Some((at, rest[..two].to_vec())), two))
        }),
    ];
    for (what, split) in wrong {
        let many = on_many(&data, Options::default(), 3, split);
        assert!(one == many, "{what}");
    }
}

#[test]
fn stopping_early_stops_every_thread() {
    let data = joined();
    let first: Vec<Call> = on_one(&data, Options::default())
        .into_iter()
        .take(40)
        .collect();
    let taken = decode_threaded(
        Threads::new(4),
        Options::default(),
        |send| {
            let mut at = 0;
            while let Ok(len) = frame_len(&data[at..]) {
                if !send(at as u64, data[at..at + len].to_vec()) {
                    break;
                }
                at += len;
            }
            Ok(())
        },
        |threaded| {
            let mut calls = Vec::new();
            let mut at = 0;
            while calls.len() < 40 {
                let call = seen(threaded.decode(at as u64, &data[at..]));
                at += call.as_ref().map_or(1, |c| c.2);
                calls.push(call);
            }
            calls
        },
    )
    .unwrap();
    assert!(first == taken);
}
