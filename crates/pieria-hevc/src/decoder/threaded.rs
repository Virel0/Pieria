//! Pictures decoded on worker threads (`docs/decisions/threads.md`), several at once: the
//! calling thread reads the stream, keeps the decoded picture buffer and hands each picture
//! out whole, with the pictures it predicts from, as soon as its last slice is in. A worker
//! publishes a picture's lines as they are finished, and a picture predicting from it waits,
//! block by block, only for the lines its vectors reach, so pictures decode in a
//! wavefront down the frames. Pictures are handed out in decoding order and every one waits
//! only for pictures before it, so the earliest always runs: none waits forever.

use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};

use pieria_core::{Error, Limits, Threads};

use super::Decoder;
use super::job::{Done, Job, Worker};
use crate::error::DecodeError;

/// The worker threads of a decoder.
#[derive(Debug)]
pub(super) struct Workers {
    jobs: Option<SyncSender<Job>>,
    /// What each picture's decoding found, or `None` from a worker that stopped unexpectedly.
    done: Receiver<Option<Result<Done, Error>>>,
    /// How many pictures may be with the workers at once.
    window: usize,
    /// How many are, and the bytes their slices hold.
    pending: usize,
    held: usize,
}

/// The most bytes the slices of the pictures with the workers hold together, unless one picture
/// alone holds more: a stream of very many tiny slices waits instead of taking memory for each
/// worker.
const MOST_HELD: usize = 64 << 20;

/// The most workers [`default_threads`] gives, as ffmpeg's HEVC decoder takes no more by default
/// (`docs/observations/hevc-threads.md`).
const MOST_WORKERS: usize = 16;

/// How many threads to decode on where the host gives no count of its own: one more than the
/// processors this process may run on (`std::thread::available_parallelism`, which follows its
/// affinity and a container's quota), at most 16, and one alone on one processor, which starts
/// no thread. That is the count ffmpeg's HEVC decoder takes by default, observed from outside
/// (`docs/decisions/threads.md`). A worker waits, block by block, for the rows of its references
/// its vectors reach, and its processor sits idle meanwhile; a worker more takes that time.
pub fn default_threads() -> Threads {
    workers_for(std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get))
}

/// The workers [`default_threads`] gives for `processors`.
fn workers_for(processors: usize) -> Threads {
    if processors < 2 {
        return Threads::ONE;
    }
    Threads::new(processors.saturating_add(1).min(MOST_WORKERS))
}

/// Runs `body` with a decoder whose pictures decode on `threads` worker threads at once,
/// within `limits`; every thread count gives the same frames in the same order, and the same
/// errors. With one thread none is started. Fails with [`Error::Thread`] if a thread can't be
/// started or stops unexpectedly. As on one thread, once the sink fails the decoder is
/// finished: later calls give the sink's error, and the stats stay where they were.
///
/// The decoder is for `body` alone: one that takes it out, as `std::mem::replace` can, and
/// returns it keeps the workers waiting for pictures, and this waits for them forever.
pub fn decode_threaded<R>(
    threads: Threads,
    limits: Limits,
    body: impl FnOnce(&mut Decoder) -> R,
) -> Result<R, Error> {
    if threads.get() <= 1 {
        return Ok(body(&mut Decoder::new(&limits)));
    }
    std::thread::scope(|scope| {
        // One picture for each worker and one waiting for the next free worker.
        let window = threads.get() + 1;
        let (jobs, queue) = mpsc::sync_channel::<Job>(1);
        let queue = Arc::new(Mutex::new(queue));
        let (finished, done) = mpsc::sync_channel(window);
        let mut handles = Vec::new();
        for _ in 0..threads.get() {
            let (queue, finished) = (Arc::clone(&queue), finished.clone());
            let spawned =
                std::thread::Builder::new().spawn_scoped(scope, move || work(&queue, &finished));
            match spawned {
                Ok(h) => handles.push(h),
                Err(_) => break,
            }
        }
        drop(finished);
        // Only the workers hold the queue's end: once all have stopped, a picture still in it goes
        // with it and is given up.
        drop(queue);
        let started = handles.len() == threads.get();
        let result = started.then(|| {
            let mut d = Decoder::new(&limits);
            d.workers = Some(Workers {
                jobs: Some(jobs),
                done,
                window,
                pending: 0,
                held: 0,
            });
            let r = body(&mut d);
            // The decoder, holding the job queue's sender, goes: the workers stop.
            drop(d);
            r
        });
        let joined = handles.into_iter().all(|h| h.join().is_ok());
        match result {
            Some(r) if joined => Ok(r),
            _ => Err(Error::Thread),
        }
    })
}

/// A worker: decodes pictures until the queue closes. A picture whose decoding panics, which
/// the lints keep out of Pieria's code, is reported as `None` and ends the worker, so the
/// calling thread fails with [`Error::Thread`] rather than wait for it.
fn work(queue: &Mutex<Receiver<Job>>, finished: &SyncSender<Option<Result<Done, Error>>>) {
    let mut worker = Worker::default();
    loop {
        let job = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = job else {
            return;
        };
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worker.run(&job))).ok();
        // Its pictures and data go before the next one is taken.
        drop(job);
        let failed = done.is_none();
        if finished.send(done).is_err() || failed {
            return;
        }
    }
}

impl Workers {
    /// Hands `job` to the workers, first taking back finished pictures while as many as may be,
    /// or as much as may be held, is with them. Gives what those pictures' decoding found.
    pub(super) fn send(&mut self, job: Job) -> Result<Vec<Done>, DecodeError> {
        let mut found = Vec::new();
        let held = job.held();
        while self.pending >= self.window
            || (self.pending > 0 && self.held.saturating_add(held) > MOST_HELD)
        {
            found.push(self.receive()?);
        }
        let sent = self.jobs.as_ref().is_some_and(|j| j.send(job).is_ok());
        if !sent {
            return Err(DecodeError::Stream(Error::Thread));
        }
        self.pending += 1;
        self.held += held;
        Ok(found)
    }

    /// How many pictures may be with the workers at once.
    pub(super) fn window(&self) -> usize {
        self.window
    }

    /// Waits for every picture with the workers. Gives what each one's decoding found.
    pub(super) fn drain(&mut self) -> Result<Vec<Done>, DecodeError> {
        let mut found = Vec::new();
        while self.pending > 0 {
            found.push(self.receive()?);
        }
        Ok(found)
    }

    /// Takes back one finished picture.
    fn receive(&mut self) -> Result<Done, DecodeError> {
        let done = self.done.recv().ok().flatten();
        self.pending = self.pending.saturating_sub(1);
        match done {
            Some(Ok(d)) => {
                self.held = self.held.saturating_sub(d.held);
                Ok(d)
            }
            Some(Err(e)) => Err(DecodeError::Stream(e)),
            None => Err(DecodeError::Stream(Error::Thread)),
        }
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        // Closing the job queue first lets the workers stop before the results are dropped.
        self.jobs = None;
    }
}

#[cfg(test)]
mod tests;
