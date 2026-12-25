//! How many frames workers read ahead of the painting, and what they take first: no output
//! shows it, only the time and the memory a decode takes.

use std::cell::Cell;

use pieria_core::Limits;

use super::super::Decoder;
use super::super::setup::{Setup, Stored};
use super::*;
use crate::craft::{Config, craft};
use crate::finished::Finished;

/// The key frame that the stream of `config` starts with, to decode, once `edit` changed what
/// is known of it.
fn frame(config: &Config, edit: impl FnOnce(&mut Setup)) -> Task {
    let unit = craft(config).units.swap_remove(0);
    let mut d = Decoder::new(&Limits::default());
    let frame = d.read_unit(&unit).unwrap().swap_remove(0);
    let mut setup = d.setup(&frame, frame.decode.as_ref().unwrap()).unwrap();
    let picture = Finished::new(setup.shape());
    let stored = Arc::new(Stored::new(&setup.ctx_unread(), picture));
    edit(&mut setup);
    Task::new(setup, unit.into(), stored)
}

/// A key frame to decode, its header saying it has `rows` rows of 4x4 blocks and as many
/// columns: what sets the bytes counted for it. Its tiles have no end of data.
fn key_frame(rows: u32) -> Task {
    let mut config = Config::random(1, [64, 64]);
    config.tiles_log2 = 0;
    frame(&config, |setup| {
        let size = &mut setup.header.size;
        (size.mi_rows, size.mi_cols) = (rows, rows);
        setup.tiles.iter_mut().for_each(|tile| tile.size = 1 << 40);
    })
}

/// A queue for `workers` that was sent `frames`.
fn sent(workers: usize, frames: impl IntoIterator<Item = Task>) -> Queue {
    let queue = Queue::new(workers);
    for frame in frames {
        queue.send(frame).unwrap();
    }
    queue
}

/// Has workers take every job there is now but painting. Gives how many frames they began.
fn begin(queue: &Queue) -> usize {
    let mut state = queue.lock();
    while let Some(job) = state.next(queue.ahead) {
        assert!(matches!(job, Job::Read(..)));
    }
    state.frames.iter().filter(|slot| slot.taken > 0).count()
}

#[test]
fn so_many_frames_are_read_besides_the_next_to_paint() {
    for (workers, ahead) in [(2, 2), (3, 2), (5, 2), (6, 3), (9, 3), (12, 3)] {
        let queue = sent(workers, (0..8).map(|_| key_frame(16)));
        assert_eq!(begin(&queue), 1 + ahead, "{workers} workers");
        // Frames being painted are none of them.
        for painting in 1..4 {
            queue.lock().frames[painting - 1].stage = Stage::Painting;
            assert_eq!(begin(&queue), painting + 1 + ahead, "{workers} workers");
        }
    }
}

#[test]
fn frames_are_read_ahead_while_what_they_leave_fits_in_256_mb() {
    const MOST: usize = 256 << 20;
    let mut begun = [0; 4];
    for rows in (100..1200).step_by(50) {
        let bytes = key_frame(rows).most_read();
        // The next to paint is read whatever it takes, and three more at most.
        let fit = (MOST / bytes).clamp(1, 4);
        let queue = sent(12, (0..6).map(|_| key_frame(rows)));
        assert_eq!(begin(&queue), fit, "{rows} rows, {bytes} bytes each");
        begun[fit - 1] += 1;
        // A frame counts for what it left once it is read: with nothing, another fits, if any
        // does beside the next to paint.
        queue.lock().frames[0].bytes = 0;
        let fit = if bytes > MOST { 1 } else { 4.min(fit + 1) };
        assert_eq!(begin(&queue), fit, "{rows} rows, {bytes} bytes each");
    }
    assert!(begun.iter().all(|&n| n > 0), "{begun:?}");
}

#[test]
fn a_row_of_the_frame_being_painted_comes_before_the_next_frame() {
    let mut config = Config::random(1, [448, 320]);
    config.intrabc = false;
    let queue = sent(2, (0..2).map(|_| frame(&config, |_| ())));
    let mut worker = Worker::default();
    // Both are read before the first is painted.
    let first = loop {
        match queue.next() {
            Some(Job::Paint(task)) => break task,
            job => queue.run(&job.unwrap(), &mut worker).unwrap(),
        }
    };
    let second = Arc::clone(&queue.lock().frames[1].task);
    let rows = Cell::new(0);
    let look = || {
        // What another worker would be given now, which leaves the row to this one.
        if first.has_a_row() {
            let job = queue.next();
            assert!(matches!(job, Some(Job::Row(task)) if Arc::ptr_eq(&task, &first)));
            rows.set(rows.get() + 1);
        }
    };
    let found = first.paint(&mut worker, &look).unwrap();
    assert!(rows.get() > 0, "no row was worth another worker's while");
    queue.painted(&first, found);
    let job = queue.next();
    assert!(matches!(job, Some(Job::Paint(task)) if Arc::ptr_eq(&task, &second)));
}
