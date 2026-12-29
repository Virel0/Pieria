//! Frames decoded on worker threads against one thread: the same frames, the same stats and the
//! same errors at the same places, however many threads there are and however they meet.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};

use pieria_av1dec::{DecodeError, Decoder, Frame, Stats, decode_threaded};
use pieria_bits::crc32_ieee;
use pieria_core::{Error, Limits, Threads};
use pieria_headers::av1::{obus, temporal_units};

/// The thread counts compared with one.
const THREADS: [usize; 5] = [2, 3, 5, 8, 16];

fn file(path: &str) -> Vec<u8> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    std::fs::read(crates.join(path)).unwrap()
}

/// The committed streams of this crate and of those that read AV1's headers.
fn streams() -> Vec<(String, Vec<u8>)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in [
        "pieria-av1dec/tests/files",
        "pieria-gpu/tests/files",
        "pieria-headers/tests/files/av1",
    ] {
        for entry in std::fs::read_dir(crates.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "obu") {
                found.push(path);
            }
        }
    }
    found.sort();
    assert!(found.len() >= 40, "{found:?}");
    let read = |path: PathBuf| (path.display().to_string(), std::fs::read(&path).unwrap());
    found.into_iter().map(read).collect()
}

/// The temporal units of `data`.
fn units(data: &[u8]) -> Vec<Vec<u8>> {
    let units = temporal_units(data, &Limits::default()).unwrap();
    units.into_iter().map(<[u8]>::to_vec).collect()
}

/// `units` with a byte in every `step` changed within the tiles of their frames, so that they
/// still hold the same OBUs.
fn damaged(units: &[Vec<u8>], step: usize) -> Vec<Vec<u8>> {
    let mut units = units.to_vec();
    for unit in &mut units {
        let last = obus(unit).unwrap().last().map(|o| o.payload.len());
        let len = unit.len();
        let from = len - last.unwrap_or(0) * 3 / 4;
        for at in (from..len).step_by(step) {
            unit[at] ^= 0x55;
        }
    }
    units
}

/// Each frame handed on: its samples' CRC-32, its size, its place and its tag.
type Frames = Vec<(u32, [u32; 2], i32, Option<u64>)>;

/// What a decode gave: the frames handed on, how it ended, and the stats then.
type Outcome = (Frames, Result<(), DecodeError>, Stats);

/// Decodes `units` on `threads` threads, the sink failing at frame `fail_at`.
fn decode(units: &[Vec<u8>], threads: usize, fail_at: Option<usize>) -> Outcome {
    let body = |d: &mut Decoder| {
        let mut frames = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            if fail_at == Some(frames.len()) {
                return Err(std::io::Error::from(std::io::ErrorKind::StorageFull));
            }
            frames.push((crc32_ieee(f.data), f.size, f.order, f.tag));
            Ok(())
        };
        let mut result = Ok(());
        for (i, unit) in units.iter().enumerate() {
            d.set_tag(Some(i as u64));
            result = d.push(unit, &mut sink);
            if result.is_err() {
                break;
            }
        }
        if result.is_ok() {
            result = d.finish(&mut sink);
        }
        let stats = d.stats();
        (frames, result, stats)
    };
    decode_threaded(Threads::new(threads), Limits::default(), body).unwrap()
}

/// Checks that `units` decode on every thread count as on one, which it gives.
fn same(units: &[Vec<u8>], fail_at: Option<usize>, what: &str) -> Outcome {
    let one = decode(units, 1, fail_at);
    for threads in THREADS {
        let many = decode(units, threads, fail_at);
        assert_eq!(
            many, one,
            "{what}: {threads} threads, failing at {fail_at:?}"
        );
    }
    one
}

/// How a decode ends whose sink fails.
fn full() -> Result<(), DecodeError> {
    Err(DecodeError::Write(std::io::ErrorKind::StorageFull))
}

#[test]
fn every_thread_count_gives_what_one_thread_does() {
    for (what, data) in streams() {
        let units = units(&data);
        // Again and again, as the threads meet in another order each time.
        for _ in 0..3 {
            let (frames, result, _) = same(&units, None, &what);
            assert!(result.is_ok() && !frames.is_empty(), "{what}");
        }
    }
}

#[test]
fn one_thread_hands_on_each_frame_with_its_unit() {
    let grained = file("pieria-av1dec/tests/files/svt-grain10.obu");
    let plain = file("pieria-av1dec/tests/files/svt-inter.obu");
    for data in [grained, plain] {
        let mut d = Decoder::new(&Limits::default());
        for (i, unit) in units(&data).iter().enumerate() {
            let mut frames = 0;
            let mut sink = |_: &Frame<'_>| {
                frames += 1;
                Ok(())
            };
            d.push(unit, &mut sink).unwrap();
            assert_eq!((frames, d.stats().frames), (1, i as u64 + 1), "unit {i}");
        }
    }
}

#[test]
fn a_damaged_stream_gives_the_same_on_threads() {
    let mut damaged_tiles = 0;
    for (what, data) in streams() {
        let units = units(&data);
        for step in [7, 97] {
            damaged_tiles += same(&damaged(&units, step), None, &what).2.damaged_tiles;
        }
        // Frames that predict from what an earlier start of the stream would have held, and
        // units that are cut.
        let _ = same(&units[1..], None, &what);
        let cut: Vec<_> = units
            .iter()
            .map(|u| u[..u.len() * 5 / 6].to_vec())
            .collect();
        let _ = same(&cut, None, &what);
    }
    assert!(damaged_tiles > 40, "{damaged_tiles}");
}

#[test]
fn a_failing_sink_ends_the_stream_with_the_stats_of_one_thread() {
    // On threads, frames past the one the sink fails at are decoded, and their damage found,
    // which one thread never sees.
    let mut damaged_tiles = 0;
    for (what, data) in streams() {
        let units = units(&data);
        for fail_at in [0, 1, 3] {
            let (frames, result, _) = same(&units, Some(fail_at), &what);
            // Unless the stream shows no more frames than that.
            assert!(result == full() || frames.len() <= fail_at, "{what}");
            let (.., stats) = same(&damaged(&units, 13), Some(fail_at), &what);
            damaged_tiles += stats.damaged_tiles;
        }
    }
    assert!(damaged_tiles > 0);
}

/// A stream, then one this decoder refuses: its first unit says it is of the High profile.
fn refused_after() -> (Vec<Vec<u8>>, usize) {
    let mut both = units(&file("pieria-av1dec/tests/files/svt-inter.obu"));
    let frames = decode(&both, 1, None).0.len();
    let mut high = units(&file("pieria-av1dec/tests/files/svt-intra.obu"));
    let at = high[0].iter().position(|&b| b == 0x0A).unwrap();
    high[0][at + 2] |= 0b0010_0000;
    both.append(&mut high);
    (both, frames)
}

#[test]
fn a_refusal_comes_after_the_frames_before_it() {
    let (units, before) = refused_after();
    let (frames, result, stats) = same(&units, None, "both");
    assert_eq!((frames.len(), stats.frames), (before, before as u64));
    assert!(
        matches!(result, Err(DecodeError::Stream(Error::Unsupported { .. }))),
        "{result:?}"
    );
}

#[test]
fn a_sink_that_fails_before_a_refusal_is_what_ends_the_stream() {
    let (units, before) = refused_after();
    assert!(before > 3, "{before}");
    for fail_at in 0..before {
        let (_, result, _) = same(&units, Some(fail_at), "both");
        assert_eq!(result, full(), "failing at {fail_at}");
    }
}

#[test]
fn a_decoder_whose_sink_failed_gives_its_error_again() {
    let units = units(&file("pieria-av1dec/tests/files/svt-inter.obu"));
    for threads in [1, 2, 5] {
        let body = |d: &mut Decoder| {
            let mut failing = |_: &Frame<'_>| Err(std::io::ErrorKind::StorageFull.into());
            let failed = units.iter().map(|u| d.push(u, &mut failing));
            let ended = failed.collect::<Vec<_>>();
            assert!(ended.iter().any(|r| r.is_err()) || d.finish(&mut failing).is_err());
            let mut taken = 0;
            let mut sink = |_: &Frame<'_>| {
                taken += 1;
                Ok(())
            };
            assert_eq!(d.push(&units[0], &mut sink), full(), "{threads} threads");
            assert_eq!(d.finish(&mut sink), full(), "{threads} threads");
            assert_eq!((taken, d.stats().frames), (0, 0), "{threads} threads");
        };
        decode_threaded(Threads::new(threads), Limits::default(), body).unwrap();
    }
}

#[test]
fn units_dropped_and_frames_skipped_are_counted_as_the_units_are_pushed() {
    let limits = Limits::default();
    let whole = units(&file("pieria-gpu/tests/files/av1-access-256x144.obu"));
    // The sequence header with the frames after the first, up to the second key frame; then
    // whole units with every third cut short.
    let header = 4 + usize::from(whole[0][3]);
    let mut given = vec![whole[0][..header].to_vec()];
    given.extend_from_slice(&whole[1..]);
    for unit in given.iter_mut().skip(10).step_by(3) {
        unit.truncate(unit.len() / 2);
    }
    let counted = |threads| {
        decode_threaded(Threads::new(threads), limits, |d| {
            let mut counts = Vec::new();
            for unit in &given {
                d.push(unit, &mut |_| Ok(())).unwrap();
                counts.push((d.units_dropped(), d.frames_skipped()));
            }
            d.finish(&mut |_| Ok(())).unwrap();
            let stats = d.stats();
            let last = (stats.dropped_units, stats.skipped_pictures);
            assert_eq!(counts.last(), Some(&last));
            counts
        })
        .unwrap()
    };
    let one = counted(1);
    assert!(one.last().is_some_and(|&(d, s)| d > 1 && s > 1));
    for threads in THREADS {
        assert_eq!(counted(threads), one, "{threads} threads");
    }
}

#[test]
fn a_frame_not_wanted_comes_with_no_samples_and_the_others_whole() {
    use std::cell::Cell;
    use std::rc::Rc;
    let grained = file("pieria-av1dec/tests/files/svt-grain10.obu");
    let plain = file("pieria-av1dec/tests/files/svt-inter.obu");
    for (data, grain) in [(&grained, true), (&grained, false), (&plain, true)] {
        let units = units(data);
        for threads in [1, 3] {
            let decode = |skip: bool| {
                let body = |d: &mut Decoder| {
                    d.set_film_grain(grain);
                    let asked = Rc::new(Cell::new(0u32));
                    if skip {
                        let count = Rc::clone(&asked);
                        d.set_wanted(Some(Box::new(move || {
                            count.set(count.get() + 1);
                            count.get().is_multiple_of(3)
                        })));
                    }
                    let mut frames = Vec::new();
                    let mut sink = |f: &Frame<'_>| {
                        frames.push((f.data.to_vec(), f.size, f.order, f.tag));
                        Ok(())
                    };
                    for (i, unit) in units.iter().enumerate() {
                        d.set_tag(Some(i as u64));
                        d.push(unit, &mut sink).unwrap();
                    }
                    d.finish(&mut sink).unwrap();
                    (frames, asked.get(), d.stats())
                };
                decode_threaded(Threads::new(threads), Limits::default(), body).unwrap()
            };
            let (all, _, stats) = decode(false);
            let (some, asked, skipping) = decode(true);
            assert!(all.len() > 3 && asked as usize == all.len());
            assert_eq!(skipping, stats);
            for (k, (whole, got)) in all.iter().zip(&some).enumerate() {
                assert!(!whole.0.is_empty());
                let wanted = (k + 1).is_multiple_of(3);
                let data = if wanted { &whole.0[..] } else { &[][..] };
                assert_eq!(
                    (&got.0[..], got.1, got.2, got.3),
                    (data, whole.1, whole.2, whole.3)
                );
            }
            assert_eq!(all.len(), some.len());
        }
    }
}
