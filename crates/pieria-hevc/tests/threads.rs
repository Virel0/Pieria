//! Pictures decoded on worker threads against one thread: the same frames, the same stats and
//! the same errors at the same places, however many threads there are and however they meet.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};

use pieria_bits::crc32_ieee;
use pieria_core::{Error, Limits, Threads};
use pieria_headers::nal::annex_b;
use pieria_hevc::{DecodeError, Decoder, Frame, Stats, decode_threaded};

/// The thread counts compared with one.
const THREADS: [usize; 5] = [2, 3, 5, 8, 16];

/// The committed streams of this crate and the GPU decoders'.
fn streams() -> Vec<PathBuf> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    for dir in ["pieria-hevc/tests/files", "pieria-gpu/tests/files"] {
        for entry in std::fs::read_dir(crates.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "hevc" || e == "h265") {
                found.push(path);
            }
        }
    }
    found.sort();
    assert!(found.len() >= 17, "{found:?}");
    found
}

/// Each frame handed on: its samples' CRC-32, its size, its order count and its tag.
type Frames = Vec<(u32, [u32; 2], i32, Option<u64>)>;

/// Decodes `data` on `threads` threads, the sink failing at frame `fail_at`: the frames handed
/// on, how it ended, and the stats then.
fn decode(
    data: &[u8],
    threads: usize,
    fail_at: Option<usize>,
) -> (Frames, Result<(), DecodeError>, Stats) {
    decode_threaded(
        Threads::new(threads),
        Limits::default(),
        |d: &mut Decoder| {
            let mut frames = Vec::new();
            let mut sink = |f: &Frame<'_>| {
                if fail_at == Some(frames.len()) {
                    return Err(std::io::Error::from(std::io::ErrorKind::StorageFull));
                }
                frames.push((crc32_ieee(f.data), f.size, f.order, f.tag));
                Ok(())
            };
            let mut result = Ok(());
            for (i, nal) in annex_b(data).into_iter().enumerate() {
                d.set_tag(Some(i as u64));
                result = d.push(nal, &mut sink);
                if result.is_err() {
                    break;
                }
            }
            if result.is_ok() {
                result = d.finish(&mut sink);
            }
            let stats = d.stats();
            (frames, result, stats)
        },
    )
    .unwrap()
}

/// Checks that `data` decodes on every thread count as on one, which it gives.
fn same(data: &[u8], fail_at: Option<usize>, what: &str) -> (Frames, Result<(), DecodeError>) {
    let one = decode(data, 1, fail_at);
    for threads in THREADS {
        let many = decode(data, threads, fail_at);
        assert_eq!(many, one, "{what}: {threads} threads");
    }
    (one.0, one.1)
}

#[test]
fn every_thread_count_gives_what_one_thread_does() {
    for path in streams() {
        let data = std::fs::read(&path).unwrap();
        let what = path.display().to_string();
        // Again and again, as the threads meet in another order each time.
        for _ in 0..3 {
            let (frames, result) = same(&data, None, &what);
            assert!(result.is_ok() && !frames.is_empty(), "{what}");
        }
    }
}

#[test]
fn a_damaged_stream_gives_the_same_on_threads() {
    for path in streams() {
        let mut data = std::fs::read(&path).unwrap();
        // Bytes through the stream changed, past its parameter sets.
        for at in (300..data.len()).step_by(997) {
            data[at] ^= 0x55;
        }
        let what = path.display().to_string();
        let _ = same(&data, None, &what);
        let _ = same(&data[..data.len() * 2 / 3], None, &what);
    }
}

#[test]
fn a_failing_sink_ends_the_stream_with_the_stats_of_one_thread() {
    for path in streams() {
        let data = std::fs::read(&path).unwrap();
        let what = path.display().to_string();
        for fail_at in [0, 1, 3] {
            let (frames, result) = same(&data, Some(fail_at), &what);
            if frames.len() == fail_at && result.is_err() {
                let full = DecodeError::Write(std::io::ErrorKind::StorageFull);
                assert_eq!(result, Err(full), "{what}");
            }
        }
    }
}

#[test]
fn a_failing_sink_leaves_later_damage_uncounted() {
    // Damage after the frame the sink fails at is found on threads and never on one.
    let mut counted = 0;
    for path in streams() {
        let mut data = std::fs::read(&path).unwrap();
        for at in (300..data.len()).step_by(397) {
            data[at] ^= 0x55;
        }
        let what = path.display().to_string();
        for fail_at in 0..6 {
            let _ = same(&data, Some(fail_at), &what);
            counted += decode(&data, 1, Some(fail_at)).2.damaged_slices;
        }
    }
    assert!(counted > 0);
}

#[test]
fn a_sink_that_fails_before_a_refusal_is_what_ends_the_stream() {
    // The stream after it is refused, which threads may find out before the frame is handed on.
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let read = |path: &str| std::fs::read(crates.join(path)).unwrap();
    let mut data = read("pieria-hevc/tests/files/inter-32.hevc");
    data.extend_from_slice(&read("pieria-headers/tests/files/hevc-422.h265"));
    let frames = decode(&data, 1, None).0.len();
    assert!(frames > 3, "{frames}");
    for fail_at in 0..frames {
        let (_, result) = same(&data, Some(fail_at), "both");
        let full = DecodeError::Write(std::io::ErrorKind::StorageFull);
        assert_eq!(result, Err(full), "failing at {fail_at}");
    }
}

#[test]
fn a_refusal_comes_after_the_frames_before_it() {
    // A stream decoded, then one in 4:2:2, which is refused: the first's frames that one
    // thread hands on before it finds out come out on any count, then the error.
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let read = |path: &str| std::fs::read(crates.join(path)).unwrap();
    let mut data = read("pieria-hevc/tests/files/inter-32.hevc");
    let (whole, _) = same(&data, None, "the first stream");
    data.extend_from_slice(&read("pieria-headers/tests/files/hevc-422.h265"));
    let (frames, result) = same(&data, None, "both");
    assert!(!frames.is_empty() && whole.starts_with(&frames));
    assert!(
        matches!(result, Err(DecodeError::Stream(Error::Unsupported { .. }))),
        "{result:?}"
    );
}
