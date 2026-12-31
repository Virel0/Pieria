//! Frames decoded on worker threads (`docs/decisions/threads.md`), several at once: the calling
//! thread reads each frame's header, keeps the reference frames and hands on the frames shown, in
//! order; the workers read, reconstruct and filter the frames, each waiting only for the rows of the
//! frames it predicts from.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use pieria_core::{Error, Limits, Threads};

use crate::decoder::Decoder;
use crate::job::Job;

/// The most workers [`default_threads`] gives.
const MOST_WORKERS: usize = 14;

/// How many threads to decode on where the host gives no count of its own: one more than the
/// processors this process may run on (`std::thread::available_parallelism`), at most 14, and one
/// alone on one processor, which starts no thread. A worker waits for the rows of the frames its
/// frame is predicted from, and its processor sits idle meanwhile; a worker more takes that time.
pub fn default_threads() -> Threads {
    let processors = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    if processors < 2 {
        return Threads::ONE;
    }
    Threads::new(processors.saturating_add(1).min(MOST_WORKERS))
}

/// The frames waiting for a worker, in decoding order: whatever a worker waits for is so done by one
/// that took its frame before.
#[derive(Default)]
struct Waiting {
    jobs: VecDeque<Box<Job>>,
    /// How many frames workers are at.
    running: usize,
    /// Whether no more will come.
    closed: bool,
}

/// What the calling thread and the workers share.
#[derive(Default)]
pub(crate) struct Queue {
    waiting: Mutex<Waiting>,
    /// Wakes a worker for a frame, and the calling thread when one was taken or finished.
    changed: Condvar,
}

impl Queue {
    /// Adds a frame once fewer than `most` are waiting or being decoded.
    pub(crate) fn push(&self, job: Box<Job>, most: usize) {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        while waiting.jobs.len() + waiting.running >= most && !waiting.closed {
            waiting = self
                .changed
                .wait(waiting)
                .unwrap_or_else(PoisonError::into_inner);
        }
        waiting.jobs.push_back(job);
        drop(waiting);
        self.changed.notify_all();
    }

    /// Waits until every frame given is decoded.
    pub(crate) fn wait(&self) {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        while !waiting.jobs.is_empty() || waiting.running > 0 {
            waiting = self
                .changed
                .wait(waiting)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// A worker: decodes frames as they come, until no more will.
    fn work(&self) {
        loop {
            let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
            let job = loop {
                if let Some(job) = waiting.jobs.pop_front() {
                    break job;
                }
                if waiting.closed {
                    return;
                }
                waiting = self
                    .changed
                    .wait(waiting)
                    .unwrap_or_else(PoisonError::into_inner);
            };
            waiting.running += 1;
            drop(waiting);
            // Counted as finished however the work ends.
            let _running = Running(self);
            job.run();
        }
    }

    fn close(&self) {
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closed = true;
        self.changed.notify_all();
    }
}

/// A frame a worker is at.
struct Running<'a>(&'a Queue);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut waiting = self
            .0
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        waiting.running -= 1;
        drop(waiting);
        self.0.changed.notify_all();
    }
}

/// Stops the workers when dropped.
struct Stop<'a>(&'a Queue);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// The worker threads of a decoder.
pub(crate) struct Workers {
    pub(crate) queue: Arc<Queue>,
    /// The most frames waiting for a worker or being decoded.
    pub(crate) most: usize,
}

/// Runs `body` with a decoder whose frames are decoded on `threads` worker threads at once, within
/// `limits`; every thread count gives the same frames in the same order. With one thread none is
/// started. Fails with [`Error::Thread`] if a thread can't be started.
///
/// On several threads a frame may be handed on some chunks after the one that shows it, the last of
/// them by [`Decoder::finish`]. The threads stop as `body` ends.
pub fn decode_threaded<R>(
    threads: Threads,
    limits: Limits,
    body: impl FnOnce(&mut Decoder) -> R,
) -> Result<R, Error> {
    if threads.get() <= 1 {
        return Ok(body(&mut Decoder::new(&limits)));
    }
    let queue = Arc::new(Queue::default());
    std::thread::scope(|scope| {
        // Stops the workers however this ends: `body` may panic.
        let stop = Stop(&queue);
        let mut workers = Vec::new();
        for _ in 0..threads.get() {
            let queue = &*queue;
            let spawned = std::thread::Builder::new().spawn_scoped(scope, move || queue.work());
            workers.push(spawned.map_err(|_| Error::Thread)?);
        }
        let mut decoder = Decoder::on(
            &limits,
            Workers {
                queue: Arc::clone(&queue),
                most: threads.get() + 1,
            },
        );
        let result = body(&mut decoder);
        drop(decoder);
        drop(stop);
        let joined = workers.into_iter().all(|w| w.join().is_ok());
        joined.then_some(result).ok_or(Error::Thread)
    })
}

#[cfg(test)]
mod tests;
