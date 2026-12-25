//! The frames with the worker threads, in decoding order, and what each worker takes next.
//!
//! A frame's tiles are read, on any threads, once the frames it takes its CDFs, segments and
//! motion from are read; then one thread begins painting it, and takes each of its rows of
//! superblocks that no other thread took. Painting starts in decoding order, so when a painter
//! waits for lines of an earlier frame, a thread is painting that frame, and the earliest waits
//! for none: no thread waits forever.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use pieria_core::Error;

use super::frame::Found;
use super::grained::Grained;
use super::job::{Task, Worker};
use crate::tools::Tools;

/// The most bytes that what was read of frames may take before they are painted, counting for a
/// frame being read the most it could leave. A frame is read whatever it takes once every frame
/// before it is being painted.
///
/// The grids of the frames read aren't counted. Each has one, which its tiles hold in parts
/// until they are put together, of 4 MB for a 4K frame and 34 bytes more for each block coded.
/// With the room a tile's list of blocks has left, at most as much as it fills, that is 40 MB
/// at most, for a frame of 4x4 blocks alone. Of an 8K frame the tapes alone may take more than
/// this, so that no other is read ahead with it.
const MOST_READ: usize = 256 << 20;

/// How many frames `workers` may read, or have read, with none of them being painted, besides
/// the next to paint. A third gave five workers 5 % at high rates alone, for some 10 MB, and
/// twelve up to 15 %.
fn ahead(workers: usize) -> usize {
    if workers > 5 { 3 } else { 2 }
}

/// How many frames with film grain may be made before they are handed on.
const GRAINED_AHEAD: usize = 3;

/// The frames with the workers, shared with them.
#[derive(Debug)]
pub(super) struct Queue {
    /// [`ahead`] of the workers there are.
    ahead: usize,
    state: Mutex<State>,
    /// Signalled when a worker may find something new to do, and when a frame is finished.
    work: Condvar,
    finished: Condvar,
}

#[derive(Debug, Default)]
struct State {
    /// The frames not finished yet, in decoding order.
    frames: VecDeque<Slot>,
    /// The frames to add film grain to, in the order they are handed on, that no thread took
    /// yet, and how many workers took that aren't handed on.
    grained: VecDeque<Arc<Grained>>,
    grained_ahead: usize,
    /// Why no more frames are decoded.
    over: Option<Error>,
}

/// A frame with the workers, and how far it is.
#[derive(Debug)]
struct Slot {
    task: Arc<Task>,
    /// How many of its tiles workers have taken, and how many are read.
    taken: usize,
    read: usize,
    tiles: usize,
    /// The bytes its tapes take, or could take while it is being read.
    bytes: usize,
    stage: Stage,
}

/// How far a frame is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Reading,
    /// Read, and put together for the painter.
    Read,
    Painting,
}

/// What a worker does next.
enum Job {
    Read(Arc<Task>, usize),
    Paint(Arc<Task>),
    /// A row of superblocks of a frame being painted.
    Row(Arc<Task>),
    Grain(Arc<Grained>),
}

impl State {
    /// The next job, if there is one now: a frame to add film grain to, which the calling
    /// thread is about to wait for, else a tile to read before a frame to paint, as the frames
    /// after it may wait for it to be read. `most_ahead` is what [`ahead`] gives.
    fn next(&mut self, most_ahead: usize) -> Option<Job> {
        if self.grained_ahead < GRAINED_AHEAD
            && self
                .grained
                .front()
                .is_some_and(|grained| grained.is_ready())
        {
            self.grained_ahead += 1;
            return self.grained.pop_front().map(Job::Grain);
        }
        let held: usize = self.frames.iter().map(|slot| slot.bytes).sum();
        let mut ahead = 0;
        for slot in &mut self.frames {
            if slot.stage == Stage::Painting {
                continue;
            }
            if slot.taken < slot.tiles {
                let most = slot.task.most_read();
                let fits = ahead <= most_ahead && held.saturating_add(most) <= MOST_READ;
                if slot.taken == 0 && ahead > 0 && !fits {
                    break;
                }
                if slot.task.setup.ready() {
                    slot.bytes = most;
                    slot.taken += 1;
                    return Some(Job::Read(Arc::clone(&slot.task), slot.taken - 1));
                }
            }
            ahead += 1;
        }
        // A row of a frame being painted before another frame: the earliest waits for nothing,
        // and those after it wait for its lines.
        let painting = |slot: &&Slot| slot.stage == Stage::Painting && slot.task.has_a_row();
        if let Some(slot) = self.frames.iter().find(painting) {
            return Some(Job::Row(Arc::clone(&slot.task)));
        }
        let mut frames = self.frames.iter_mut();
        let slot = frames.find(|slot| slot.stage != Stage::Painting)?;
        if slot.stage != Stage::Read {
            return None;
        }
        slot.stage = Stage::Painting;
        Some(Job::Paint(Arc::clone(&slot.task)))
    }

    fn slot(&mut self, task: &Arc<Task>) -> Option<&mut Slot> {
        self.frames.iter_mut().find(|s| Arc::ptr_eq(&s.task, task))
    }
}

impl Queue {
    /// A queue for `workers` threads.
    pub(super) fn new(workers: usize) -> Self {
        Self {
            ahead: ahead(workers),
            state: Mutex::default(),
            work: Condvar::new(),
            finished: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hands the workers `task`, the next frame in decoding order.
    pub(super) fn send(&self, task: Task) -> Result<(), Error> {
        let mut state = self.lock();
        if let Some(e) = &state.over {
            return Err(e.clone());
        }
        state.frames.push_back(Slot {
            tiles: task.setup.tiles.len().max(1),
            task: Arc::new(task),
            taken: 0,
            read: 0,
            bytes: 0,
            stage: Stage::Reading,
        });
        drop(state);
        self.work.notify_all();
        Ok(())
    }

    /// Has the workers make `frame`, the next to hand on that has film grain, once it is
    /// decoded.
    pub(super) fn send_grained(&self, frame: Arc<Grained>) -> Result<(), Error> {
        let mut state = self.lock();
        if let Some(e) = &state.over {
            return Err(e.clone());
        }
        state.grained.push_back(frame);
        drop(state);
        self.work.notify_one();
        Ok(())
    }

    /// Waits until a worker has made `frame`, which is decoded, or takes it back if none began.
    pub(super) fn wait_grained(&self, frame: &Arc<Grained>) -> Result<(), Error> {
        let mut state = self.lock();
        if let Some(at) = state.grained.iter().position(|g| Arc::ptr_eq(g, frame)) {
            state.grained.remove(at);
            return Ok(());
        }
        drop(state);
        self.wait(|| frame.is_made())?;
        self.lock().grained_ahead -= 1;
        self.work.notify_one();
        Ok(())
    }

    /// Waits until `done`, which a worker brings about.
    pub(super) fn wait(&self, done: impl Fn() -> bool) -> Result<(), Error> {
        let mut state = self.lock();
        while !done() {
            if let Some(e) = &state.over {
                return Err(e.clone());
            }
            let woken = self.finished.wait(state);
            state = woken.unwrap_or_else(PoisonError::into_inner);
        }
        Ok(())
    }

    /// Stops the workers, and gives up the frames with them, so that no thread waits for one.
    /// What waits for a frame, or sends one, gets `why`.
    pub(super) fn stop(&self, why: Error) {
        let mut state = self.lock();
        state.over.get_or_insert(why);
        for slot in state.frames.drain(..) {
            slot.task.give_up();
        }
        state.grained.clear();
        drop(state);
        self.work.notify_all();
        self.finished.notify_all();
    }

    /// Does the queue's jobs, on a worker thread, until it is stopped. A job that panics, which
    /// the lints keep out of Pieria's code, stops them all.
    pub(super) fn work(&self) {
        let mut worker = Worker::default();
        while let Some(job) = self.next() {
            let run = std::panic::AssertUnwindSafe(|| self.run(&job, &mut worker));
            let done = std::panic::catch_unwind(run).unwrap_or(Err(Error::Thread));
            if let Err(e) = done {
                self.stop(e);
            }
        }
    }

    /// Waits for the next job. None once the queue is stopped.
    fn next(&self) -> Option<Job> {
        let mut state = self.lock();
        loop {
            if state.over.is_some() {
                return None;
            }
            if let Some(job) = state.next(self.ahead) {
                return Some(job);
            }
            let woken = self.work.wait(state);
            state = woken.unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn run(&self, job: &Job, worker: &mut Worker) -> Result<(), Error> {
        match job {
            Job::Read(task, number) => {
                task.read_tile(*number)?;
                let whole = self.lock().slot(task).is_some_and(|slot| {
                    slot.read += 1;
                    slot.read == slot.tiles
                });
                // Its CDFs may be there for the next frame: not before the lock was taken, or a
                // worker that just looked for them would miss it.
                self.work.notify_all();
                if whole {
                    let bytes = task.join()?;
                    if let Some(slot) = self.lock().slot(task) {
                        slot.stage = Stage::Read;
                        slot.bytes = bytes;
                    }
                }
            }
            Job::Paint(task) => {
                let found = task.paint(worker, &|| self.wake())?;
                self.painted(task, found);
            }
            Job::Row(task) => {
                let found = task.row(worker, &|| self.wake());
                self.painted(task, found);
            }
            Job::Grain(frame) => {
                frame.bytes()?;
                // Not between the calling thread's look at the frame and its wait.
                drop(self.lock());
                self.finished.notify_all();
            }
        }
        self.work.notify_all();
        Ok(())
    }

    /// Has a waiting worker look for a job again.
    fn wake(&self) {
        // Not between its look and its wait.
        drop(self.lock());
        self.work.notify_one();
    }

    /// Takes `task` off the queue if `found` is what decoding its frame found: the worker did
    /// the last of it.
    fn painted(&self, task: &Arc<Task>, found: Option<(Found, Tools)>) {
        let Some(found) = found else {
            return;
        };
        let mut state = self.lock();
        // Once the queue is stopped the frame may have been predicted from frames given up,
        // and is as good as not decoded. If it isn't, none was given up until now.
        if state.over.is_none() {
            let _ = task.report.set(found);
        }
        state.frames.retain(|slot| !Arc::ptr_eq(&slot.task, task));
        drop(state);
        self.finished.notify_all();
    }
}

#[cfg(test)]
mod tests;
