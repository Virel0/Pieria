//! How a decode that fails ends: with the same frames handed on, error and stats on every
//! thread count, where threads have decoded pictures one thread never came to.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};

use pieria_core::{Limits, Threads};
use pieria_h264::{DecodeError, Frame, Stats, decode_threaded};
use pieria_headers::nal::annex_b;

/// The thread counts compared with one.
const THREADS: [usize; 5] = [2, 3, 5, 8, 16];

/// The crate's own streams.
fn streams() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "h264"))
        .collect();
    found.sort();
    assert!(found.len() >= 20, "{found:?}");
    found
}

/// Decodes `data` on `threads` threads, the sink failing at frame `fail_at`: the frames handed
/// on, how it ended, and the stats then.
fn ending(
    data: &[u8],
    threads: usize,
    fail_at: Option<usize>,
) -> (usize, Result<(), DecodeError>, Stats) {
    decode_threaded(Threads::new(threads), Limits::default(), |d| {
        let mut frames = 0;
        let mut sink = |_: &Frame<'_>| {
            if fail_at == Some(frames) {
                return Err(std::io::Error::from(std::io::ErrorKind::StorageFull));
            }
            frames += 1;
            Ok(())
        };
        let mut run = || {
            for nal in annex_b(data) {
                d.push(nal, &mut sink)?;
            }
            d.finish(&mut sink)
        };
        let result = run();
        (frames, result, d.stats())
    })
    .unwrap()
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
        for fail_at in 0..6 {
            let one = ending(&data, 1, Some(fail_at));
            counted += one.2.damaged_slices;
            for threads in THREADS {
                let many = ending(&data, threads, Some(fail_at));
                let what = path.display();
                assert_eq!(many, one, "{what}, failing at {fail_at}: {threads} threads");
            }
        }
    }
    assert!(counted > 0);
}

#[test]
fn a_sink_that_fails_before_a_refusal_is_what_ends_the_stream() {
    // Data partitioning, which is refused: threads may come to it before a frame that one
    // thread hands on first.
    let full = DecodeError::Write(std::io::ErrorKind::StorageFull);
    for path in streams() {
        let mut data = std::fs::read(&path).unwrap();
        data.extend_from_slice(&[0, 0, 1, 0x62, 0x80]);
        let (frames, refused, _) = ending(&data, 1, None);
        assert!(matches!(refused, Err(DecodeError::Stream(_))));
        for fail_at in 0..frames {
            for threads in [1, 2, 3, 5, 8, 16] {
                let (_, result, _) = ending(&data, threads, Some(fail_at));
                let what = path.display();
                assert_eq!(result, Err(full.clone()), "{what}: {fail_at}, {threads}");
            }
        }
    }
}
