//! Pictures decoded on worker threads (`docs/decisions/threads.md`), several at once: the
//! calling thread reads the stream, keeps the decoded picture buffer and hands each picture
//! out whole, with the pictures it predicts from, as soon as its last slice is in. A worker
//! publishes a picture's rows as they are finished, and a picture predicting from it waits,
//! macroblock by macroblock, only for the rows its vectors reach, so pictures decode in a
//! wavefront down the frames. Pictures are handed out in decoding order and every one waits
//! only for pictures before it, so the earliest always runs: none waits forever.

use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};

use pieria_core::{Error, Limits, Threads};

use super::Decoder;
use super::job::{Done, Job, Worker};
use crate::error::DecodeError;
use crate::frame::Pool;

/// The worker threads of a decoder.
#[derive(Debug)]
pub(crate) struct Workers {
    jobs: Option<SyncSender<Job>>,
    /// What each picture's decoding found, or `None` from a worker that stopped unexpectedly.
    done: Receiver<Option<Result<Done, Error>>>,
    /// How many pictures may be with the workers at once.
    window: usize,
    /// How many are.
    pending: usize,
}

/// The most processors free for which [`default_threads`] gives a worker more.
const SPARE_UP_TO: usize = 4;

/// How many threads to decode on where the host gives the decoder the processors free now
/// (`Threads::free`) rather than a count of its own: one more where 2 to 4 are free, the count
/// given otherwise (`docs/decisions/threads.md`). A worker waits, block by block, for the rows
/// of its references its vectors reach, and its processor sits idle meanwhile; a worker more
/// takes that time. On 4 cores 5 workers decoded up to 7 % faster than 4; on 16 processors one
/// more made no difference measured, and cost a picture's memory. One alone starts no thread.
pub fn default_threads(free: Threads) -> Threads {
    match free.get() {
        n @ 2..=SPARE_UP_TO => Threads::new(n + 1),
        _ => free,
    }
}

/// Runs `body` with a decoder whose pictures decode on `threads` worker threads at once,
/// within `limits`; every thread count gives the same frames in the same order, and the same
/// errors. With one thread none is started. Fails with [`Error::Thread`] if a thread can't be
/// started or stops unexpectedly. As on one thread, once the sink fails the decoder is
/// finished: later calls give the sink's error, and the stats stay where they were.
pub fn decode_threaded<R>(
    threads: Threads,
    limits: Limits,
    body: impl FnOnce(&mut Decoder) -> R,
) -> Result<R, Error> {
    if threads.get() <= 1 {
        return Ok(body(&mut Decoder::new(&limits)));
    }
    let pool = Pool::default();
    std::thread::scope(|scope| {
        // One picture for each worker and one waiting for the next free worker.
        let window = threads.get() + 1;
        let (jobs, queue) = mpsc::sync_channel::<Job>(1);
        let queue = Arc::new(Mutex::new(queue));
        let (finished, done) = mpsc::sync_channel(window);
        let mut handles = Vec::new();
        for _ in 0..threads.get() {
            let (queue, finished, pool) = (Arc::clone(&queue), finished.clone(), pool.clone());
            let spawned = std::thread::Builder::new()
                .spawn_scoped(scope, move || work(&queue, &finished, &pool));
            match spawned {
                Ok(h) => handles.push(h),
                Err(_) => break,
            }
        }
        drop(finished);
        let started = handles.len() == threads.get();
        let result = started.then(|| {
            let mut d = Decoder::new(&limits);
            d.pool = pool.clone();
            d.workers = Some(Workers {
                jobs: Some(jobs),
                done,
                window,
                pending: 0,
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
fn work(
    queue: &Mutex<Receiver<Job>>,
    finished: &SyncSender<Option<Result<Done, Error>>>,
    pool: &Pool,
) {
    let mut worker = Worker::default();
    loop {
        let job = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = job else {
            return;
        };
        let done =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worker.run(&job, pool))).ok();
        // Its pictures and data go before the next one is taken.
        drop(job);
        let failed = done.is_none();
        if finished.send(done).is_err() || failed {
            return;
        }
    }
}

impl Workers {
    /// Hands `job` to the workers, first taking back a finished picture if as many as may be
    /// are with them. Gives what that picture's decoding found.
    pub(super) fn send(&mut self, job: Job) -> Result<Option<Done>, DecodeError> {
        let mut found = None;
        if self.pending >= self.window {
            found = Some(self.receive()?);
        }
        let sent = self.jobs.as_ref().is_some_and(|j| j.send(job).is_ok());
        if !sent {
            return Err(DecodeError::Stream(Error::Thread));
        }
        self.pending += 1;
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
            Some(Ok(d)) => Ok(d),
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
