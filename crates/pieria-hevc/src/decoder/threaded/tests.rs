use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use pieria_core::{Error, Limits, Threads};
use pieria_headers::nal::annex_b;

use super::{Done, decode_threaded};
use crate::decoder::job::Found;
use crate::error::DecodeError;

#[test]
fn workers_that_all_stop_end_the_decode_rather_than_hang_it() {
    // Every worker panics on its first picture: pictures still queued for them go with the
    // queue, and must be given up, or handing on the frames waits for them forever. Which are
    // still queued then hangs on the stream's order and the count, so every one is tried.
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files");
    let mut tried = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "hevc") {
            for threads in 2..=6 {
                ends(&path, threads);
                tried += 1;
            }
        }
    }
    assert!(tried >= 55, "{tried}");
}

/// Decodes the stream at `path` on `threads` threads whose workers all panic, and checks the
/// decode ends with `Error::Thread` within 30 seconds.
fn ends(path: &Path, threads: usize) {
    let data = std::fs::read(path).unwrap();
    let what = format!("{}, {threads} threads", path.display());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let r = decode_threaded(Threads::new(threads), Limits::default(), |d| {
            d.panic_jobs = true;
            let mut sink = |_: &crate::Frame<'_>| Ok(());
            for nal in annex_b(&data) {
                d.push(nal, &mut sink)?;
            }
            d.finish(&mut sink)
        });
        let _ = tx.send(r);
    });
    let r = rx
        .recv_timeout(Duration::from_secs(30))
        .unwrap_or_else(|_| panic!("{what}: the decode hangs"));
    assert!(
        matches!(
            r,
            Err(Error::Thread) | Ok(Err(DecodeError::Stream(Error::Thread)))
        ),
        "{what}: {r:?}"
    );
}

#[test]
fn the_ledger_holds_only_pictures_not_yet_settled() {
    // Pictures decoded but never put out (refused by the buffer, or a stream of them) leave
    // nothing behind in the ledger once back.
    let mut d = crate::Decoder::new(&Limits::default());
    for _ in 0..10_000 {
        let index = d.ledger.open();
        d.take_back(&Done {
            index,
            found: Found {
                damaged_slices: 1,
                concealed_blocks: 2,
            },
            ..Done::default()
        });
    }
    assert!(d.ledger.held() <= 1, "{}", d.ledger.held());
    assert_eq!(d.ledger.sum_before(10_000).damaged_slices, 10_000);
}

#[test]
fn takes_a_worker_more_than_the_processors_up_to_16() {
    let counts: Vec<usize> = [0, 1, 2, 3, 4, 5, 8, 15, 16, 17, 64, usize::MAX]
        .map(|n| super::workers_for(n).get())
        .into();
    assert_eq!(counts, [1, 1, 3, 4, 5, 6, 9, 16, 16, 16, 16, 16]);
}
