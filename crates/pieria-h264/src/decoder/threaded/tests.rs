use std::sync::mpsc;
use std::time::Duration;

use pieria_core::{Error, Limits, Threads};
use pieria_headers::nal::annex_b;

use super::decode_threaded;
use crate::error::DecodeError;

#[test]
fn workers_that_all_stop_end_the_decode_rather_than_hang_it() {
    // Every worker panics on its first picture: pictures still queued for them go with the
    // queue, and must be given up, or handing on the frames waits for them forever. Streams
    // with no B-frames put each picture out as it ends, so the calling thread waits for the
    // pictures queued.
    for (name, threads) in [
        ("pieria-h264/tests/files/cavlc-intra.h264", 2),
        ("pieria-vaapi/tests/files/h264-baseline-174x142.h264", 2),
        ("pieria-h264/tests/files/cabac-temporal.h264", 3),
    ] {
        ends(name, threads);
    }
}

#[test]
fn a_picture_queued_when_every_worker_has_stopped_is_given_up() {
    // Whether one is still queued then hangs on the stream's order and the count, so every
    // committed stream is tried.
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files");
    let mut tried = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.ends_with(".h264") {
            for threads in 2..=6 {
                ends(&format!("pieria-h264/tests/files/{name}"), threads);
                tried += 1;
            }
        }
    }
    assert!(tried >= 100, "{tried}");
}

/// Decodes the stream `name` on `threads` threads whose workers all panic, and checks the
/// decode ends with `Error::Thread` within 30 seconds.
fn ends(name: &str, threads: usize) {
    let path = format!("{}/../{name}", env!("CARGO_MANIFEST_DIR"));
    let data = std::fs::read(path).unwrap();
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
        .unwrap_or_else(|_| panic!("{name}: the decode hangs"));
    assert!(
        matches!(
            r,
            Err(Error::Thread) | Ok(Err(DecodeError::Stream(Error::Thread)))
        ),
        "{name}: {r:?}"
    );
}

#[test]
fn a_picture_dropped_undecoded_is_given_up() {
    // A job dropped without a worker running it, as when every worker has stopped and the
    // queue goes with it, leaves its picture finished, if empty, rather than waited for.
    let data = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/files/cabac-temporal.h264"
    ))
    .unwrap();
    let mut d = crate::Decoder::new(&Limits::default());
    let mut sink = |_: &crate::Frame<'_>| Ok(());
    for nal in annex_b(&data).into_iter().take(3) {
        d.push(nal, &mut sink).unwrap();
    }
    let frame = d.unrun_job().unwrap();
    assert!(frame.finished());
}

#[test]
fn the_ledger_holds_only_pictures_not_yet_settled() {
    // Pictures decoded but never put out (refused by the buffer, or a stream of them) leave
    // nothing behind in the ledger once back.
    let mut d = crate::Decoder::new(&Limits::default());
    for _ in 0..10_000 {
        let index = d.ledger.open();
        d.take_back(Some(super::Done {
            index,
            damaged_slices: 1,
            concealed_macroblocks: 2,
        }));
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

#[test]
fn many_workers_hold_fewer_pictures_each_and_read_no_further_ahead() {
    let counts = [2, 3, 5, 8, 9, 12, 16].map(|n| (super::most(n), super::ahead(n)));
    assert_eq!(
        counts,
        [
            (3, 1),
            (4, 10),
            (6, 16),
            (9, 25),
            (9, 25),
            (11, 25),
            (13, 25)
        ]
    );
}
