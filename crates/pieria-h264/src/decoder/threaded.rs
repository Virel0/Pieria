//! Pictures decoded on worker threads (`docs/decisions/threads.md`), several at once: the
//! calling thread reads the stream, keeps the decoded picture buffer and hands each picture
//! out whole, with the pictures it predicts from, as soon as its last slice is in. A worker
//! publishes a picture's rows as they are finished, and a picture predicting from it waits,
//! macroblock by macroblock, only for the rows its vectors reach, so pictures decode in a
//! wavefront down the frames. Pictures are handed out in decoding order and every one waits
//! only for pictures before it, so the earliest always runs: none waits forever.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, SyncSender};

use pieria_core::{Error, Limits, Threads};

use super::Decoder;
use super::job::{Done, Job, Worker};
use super::queue::Queue;
use crate::error::DecodeError;
use crate::frame::{Frame, Pool};
use crate::store::Stored;

/// The worker threads of a decoder.
#[derive(Debug)]
pub(crate) struct Workers {
    queue: Arc<Queue>,
    /// What each picture's decoding found, or `None` from a worker that stopped unexpectedly.
    done: Receiver<Option<Result<Done, Error>>>,
    /// How many pictures may be with the workers at once, read ahead of them or being decoded.
    window: usize,
    /// How many are.
    pending: usize,
    /// How many of them may be taken by a worker and not yet back.
    most: usize,
    /// The pictures with the workers that predict from no other, which may be taken ahead of
    /// their turn, by their place in decoding order.
    alone: Vec<(u64, Arc<Frame>)>,
}

/// How many pictures the calling thread reads ahead of `workers` workers: those among which a
/// picture that predicts from no other is looked for, to start it ahead of its turn
/// ([`Queue`]). Such a picture takes as long as three or four of the others, more where it is
/// large, and the other workers go through that many each meanwhile.
/// Past eight workers it reads no further: each picture read ahead keeps its data, and the
/// pictures it predicts from, until it is decoded.
/// Two workers read one ahead, as before, and start none ahead of its turn: with one of them on
/// such a picture the other alone went through the pictures before it, and the two took 1.6 %
/// longer.
fn ahead(workers: usize) -> usize {
    if workers < 3 {
        return 1;
    }
    3 * workers.min(8) + 1
}

/// How many pictures may be taken by one of `workers` workers and not yet back with the calling
/// thread: one for each and one more up to eight workers, as when none was read ahead, and one
/// for every two workers past eight. Each such picture holds its samples, and with pictures
/// read ahead the workers are never short of one to take: before, many workers were rarely all
/// busy, and held fewer pictures than they might
/// (`docs/benchmarks/2027-01-01-h264-cpu-ahead.md`).
fn most(workers: usize) -> usize {
    workers.min(8) + 1 + workers.saturating_sub(8) / 2
}

/// The most workers [`default_threads`] gives, as ffmpeg's H.264 decoder takes no more by default
/// (`docs/observations/h264-threads.md`).
const MOST_WORKERS: usize = 16;

/// How many threads to decode on where the host gives no count of its own: one more than the
/// processors this process may run on (`std::thread::available_parallelism`, which follows its
/// affinity and a container's quota), at most 16, and one alone on one processor, which starts
/// no thread. That is the count ffmpeg's H.264 decoder takes by default, observed from outside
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
        // One picture for each worker, and those read ahead of them.
        let window = threads.get() + ahead(threads.get());
        let most = most(threads.get());
        let queue = Arc::new(Queue::new(most, threads.get() >= 3));
        let (finished, done) = mpsc::sync_channel(window);
        let mut handles = Vec::new();
        for _ in 0..threads.get() {
            let (jobs, finished, pool) = (Arc::clone(&queue), finished.clone(), pool.clone());
            queue.join();
            let spawned = std::thread::Builder::new()
                .spawn_scoped(scope, move || work(&jobs, &finished, &pool));
            match spawned {
                Ok(h) => handles.push(h),
                Err(_) => {
                    queue.leave();
                    break;
                }
            }
        }
        drop(finished);
        let started = handles.len() == threads.get();
        if !started {
            queue.close();
        }
        let result = started.then(|| {
            let mut d = Decoder::new(&limits);
            d.pool = pool.clone();
            d.workers = Some(Workers {
                queue,
                done,
                window,
                pending: 0,
                most,
                alone: Vec::new(),
            });
            let r = body(&mut d);
            // The decoder goes, and closes the queue: the workers stop.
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

/// Counts a worker out of the queue when its thread ends, however it ends.
struct Leaving<'a>(&'a Queue);

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        self.0.leave();
    }
}

/// A worker: decodes pictures until the queue closes. A picture whose decoding panics, which
/// the lints keep out of Pieria's code, is reported as `None` and ends the worker, so the
/// calling thread fails with [`Error::Thread`] rather than wait for it.
fn work(queue: &Queue, finished: &SyncSender<Option<Result<Done, Error>>>, pool: &Pool) {
    let _leaving = Leaving(queue);
    let mut worker = Worker::default();
    while let Some((job, _)) = queue.take() {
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
        if job.alone {
            self.alone.push((job.index, Arc::clone(&job.frame)));
        }
        if !self.queue.push(job) {
            return Err(DecodeError::Stream(Error::Thread));
        }
        self.pending += 1;
        Ok(found)
    }

    /// How many pictures may be taken by a worker and not yet back with the calling thread.
    pub(super) fn most(&self) -> usize {
        self.most
    }

    /// Whether `stored` can't be waited for unless pictures are taken back meanwhile: the
    /// workers take no more pictures than are back, and it isn't begun, or is ahead of its
    /// turn, where it may wait for a picture before it that isn't begun either.
    pub(super) fn held_up(&self, stored: &Stored) -> bool {
        let ahead = || {
            let at = self.queue.ahead()?;
            self.alone.iter().find(|(index, _)| *index == at)
        };
        !stored.begun() || (!stored.finished() && ahead().is_some_and(|(_, f)| stored.holds(f)))
    }

    /// Waits for every picture with the workers. Gives what each one's decoding found.
    pub(super) fn drain(&mut self) -> Result<Vec<Done>, DecodeError> {
        let mut found = Vec::new();
        while self.pending > 0 {
            found.push(self.receive()?);
        }
        Ok(found)
    }

    /// Waits for one picture with the workers, if any is, and gives what its decoding found.
    pub(super) fn next(&mut self) -> Option<Result<Done, DecodeError>> {
        (self.pending > 0).then(|| self.receive())
    }

    /// Takes back one finished picture.
    fn receive(&mut self) -> Result<Done, DecodeError> {
        let done = self.done.recv().ok().flatten();
        self.pending = self.pending.saturating_sub(1);
        let index = done.as_ref().and_then(|d| d.as_ref().ok()).map(|d| d.index);
        self.queue.back(index);
        self.alone.retain(|(at, _)| Some(*at) != index);
        match done {
            Some(Ok(d)) => Ok(d),
            Some(Err(e)) => Err(DecodeError::Stream(e)),
            None => Err(DecodeError::Stream(Error::Thread)),
        }
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        // Closing the queue first lets the workers stop before the results are dropped.
        self.queue.close();
    }
}

#[cfg(test)]
mod tests;
