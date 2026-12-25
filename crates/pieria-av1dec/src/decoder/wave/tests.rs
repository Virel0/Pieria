//! Rows of superblocks painted by several workers: the frames are those of one thread, and one
//! worker ends each.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use pieria_core::{Limits, Threads};

use super::super::Decoder;
use super::super::frame::{Found, decode_frame};
use super::super::job::{Task, Worker};
use super::super::setup::Stored;
use super::super::threaded::decode_threaded;
use super::super::tiles::FromUnit;
use super::Progress;
use crate::Frame;
use crate::craft::{Config, craft};
use crate::finished::Finished;
use crate::picture::of_either;
use crate::tools::Tools;

/// The first frame of the stream of `config`, a key frame, its tiles read for the workers, and
/// the frame as one thread decodes it.
fn read(config: &Config) -> (Task, Stored) {
    let unit = craft(config).units.swap_remove(0);
    let mut d = Decoder::new(&Limits::default());
    let frame = d.read_unit(&unit).unwrap().swap_remove(0);
    let setup = d.setup(&frame, frame.decode.as_ref().unwrap()).unwrap();
    let (mut found, mut tools) = (Found::default(), Tools::default());
    let one = decode_frame(&mut FromUnit(&unit), &setup, &mut found, &mut tools).unwrap();
    let picture = Finished::new(setup.shape());
    let stored = Arc::new(Stored::new(&setup.ctx_unread(), picture));
    let tiles = setup.tiles.len();
    let task = Task::new(setup, unit.into(), stored);
    (0..tiles).for_each(|tile| task.read_tile(tile).unwrap());
    task.join().unwrap();
    (task, one)
}

/// Every sample of `stored`, a plane after another.
fn samples(stored: &Stored) -> Vec<u32> {
    of_either!(stored.picture.all(), p => {
        let planes = p.planes.iter().flat_map(|plane| plane.data);
        planes.map(|&s| s.into()).collect()
    })
}

#[test]
fn a_frame_painted_by_workers_that_join_is_the_frame_of_one_thread() {
    let mut rows_by_others = 0;
    for seed in 0..10 {
        let mut config = Config::random(seed, [[320, 256], [192, 448]][seed as usize % 2]);
        config.intrabc = false;
        let (task, one) = read(&config);
        assert!(
            !task.has_a_row(),
            "seed {seed}: not before it is being painted"
        );
        let (ended, over) = (AtomicUsize::new(0), AtomicBool::new(false));
        let others = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    let mut worker = Worker::default();
                    while !over.load(Ordering::Relaxed) {
                        if task.has_a_row() {
                            others.fetch_add(1, Ordering::Relaxed);
                            let found = task.row(&mut worker, &|| {});
                            ended.fetch_add(usize::from(found.is_some()), Ordering::Relaxed);
                        }
                        std::thread::yield_now();
                    }
                });
            }
            // The first worker goes on once another took the row it says is worth taking.
            let woke = || {
                while task.has_a_row() && others.load(Ordering::Relaxed) == 0 {
                    std::thread::yield_now();
                }
            };
            let found = task.paint(&mut Worker::default(), &woke).unwrap();
            ended.fetch_add(usize::from(found.is_some()), Ordering::Relaxed);
            // The last of the frame may be another worker's.
            task.stored.picture.all();
            while ended.load(Ordering::Relaxed) == 0 {
                std::thread::yield_now();
            }
            over.store(true, Ordering::Relaxed);
        });
        assert_eq!(
            ended.load(Ordering::Relaxed),
            1,
            "seed {seed}: one worker ends it"
        );
        assert!(!task.has_a_row() && task.row(&mut None, &|| {}).is_none());
        assert!(
            samples(&task.stored) == samples(&one),
            "seed {seed}: {config:?}"
        );
        rows_by_others += usize::from(others.load(Ordering::Relaxed) > 0);
    }
    assert_eq!(
        rows_by_others, 10,
        "each frame has a row for another worker"
    );
}

#[test]
fn frames_of_many_rows_and_tiles_are_the_same_on_every_thread_count() {
    let decode = |units: &[Vec<u8>], threads: usize| {
        let body = |d: &mut Decoder| {
            let mut frames = Vec::new();
            let mut sink = |f: &Frame<'_>| {
                frames.push((f.size, f.data.to_vec()));
                Ok(())
            };
            let pushed = units.iter().try_for_each(|unit| d.push(unit, &mut sink));
            let ended = pushed.and_then(|()| d.finish(&mut sink));
            (frames, ended, d.stats())
        };
        decode_threaded(Threads::new(threads), Limits::default(), body).unwrap()
    };
    for seed in 0..8 {
        let mut config = Config::random(seed, [[448, 320], [128, 704]][seed as usize % 2]);
        (config.inter, config.intrabc) = (true, false);
        config.tiles_log2 = (seed % 3) as u32;
        let crafted = craft(&config);
        let one = decode(&crafted.units, 1);
        assert!(one.0 == crafted.frames, "seed {seed}: {config:?}");
        for threads in [2, 4, 7, 12] {
            let many = decode(&crafted.units, threads);
            assert!(many == one, "seed {seed}, {threads} threads: {config:?}");
        }
    }
}

#[test]
fn a_row_waits_until_the_row_above_is_far_enough() {
    let progress = Progress::default();
    let reached = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for n in 1..=4 {
                progress.wait(n);
                reached.store(n, Ordering::SeqCst);
            }
        });
        for n in 1..=4 {
            // Not before it is said to be painted.
            for _ in 0..20 {
                assert!(reached.load(Ordering::SeqCst) < n);
                std::thread::yield_now();
            }
            progress.set(n);
            while reached.load(Ordering::SeqCst) < n {
                std::thread::yield_now();
            }
        }
    });
    // What is painted already is not waited for.
    progress.wait(3);
}

#[test]
fn a_row_that_panics_lets_go_the_row_below() {
    let mut config = Config::random(1, [448, 320]);
    // One tile, or the second row may wait for nothing.
    (config.intrabc, config.tiles_log2) = (false, 0);
    let task = Arc::new(read(&config).0);
    let (ended, end) = mpsc::channel();
    let (first, first_ended) = (Arc::clone(&task), ended.clone());
    let (halfway, second_row) = mpsc::channel();
    std::thread::spawn(move || {
        // Two superblocks into the first row, once the other thread has the second.
        let stop = || {
            halfway.send(()).unwrap();
            while first.has_a_row() {
                std::thread::yield_now();
            }
            panic!("a worker stopping, for a test");
        };
        let paint = || first.paint(&mut Worker::default(), &stop).is_ok();
        let painted = catch_unwind(AssertUnwindSafe(paint));
        first_ended.send(painted.is_err()).unwrap();
    });
    std::thread::spawn(move || {
        second_row.recv().unwrap();
        // It waits for the rest of the row above, which won't come.
        let found = task.row(&mut Worker::default(), &|| ());
        ended.send(found.is_none()).unwrap();
    });
    for _ in 0..2 {
        assert_eq!(end.recv_timeout(Duration::from_secs(30)), Ok(true));
    }
}
