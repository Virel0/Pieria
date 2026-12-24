//! Frames decoded on worker threads (`docs/decisions/threads.md`), several at once: the calling
//! thread reads the stream's headers, keeps the reference slots and hands on the frames shown,
//! in order; the workers read tiles and paint frames (`queue.rs`, `job.rs`).

use std::sync::Arc;

use pieria_core::{Error, Limits, Threads};

use super::Decoder;
use super::queue::Queue;

/// The most workers [`default_threads`] gives.
const MOST_WORKERS: usize = 12;

/// How many threads to decode on where the host gives no count of its own: one more than the
/// processors this process may run on (`std::thread::available_parallelism`, which follows its
/// affinity and a container's quota), at most 12, and one alone on one processor, which starts
/// no thread. A worker painting a frame waits for the lines of the frames it predicts from, and
/// its processor sits idle meanwhile; a worker more takes that time.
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

/// Runs `body` with a decoder whose frames decode on `threads` worker threads at once, within
/// `limits`; every thread count gives the same frames in the same order, and the same errors.
/// With one thread none is started. Fails with [`Error::Thread`] if a thread can't be started.
///
/// On several threads a frame may be handed on some units after the one that shows it, the last
/// of them by [`Decoder::finish`], and an error may come as late; [`Decoder::stats`] counts what
/// came before the frames handed on. The threads stop as `body` ends, so a decoder taken out of
/// it decodes nothing more: it gives [`Error::Thread`].
pub fn decode_threaded<R>(
    threads: Threads,
    limits: Limits,
    body: impl FnOnce(&mut Decoder) -> R,
) -> Result<R, Error> {
    if threads.get() <= 1 {
        return Ok(body(&mut Decoder::new(&limits)));
    }
    let queue = Arc::new(Queue::new(threads.get()));
    std::thread::scope(|scope| {
        // Stops the workers however this ends: `body` may panic, or keep the decoder.
        let stop = Stop(&queue);
        let mut workers = Vec::new();
        for _ in 0..threads.get() {
            let queue = &*queue;
            let spawned = std::thread::Builder::new().spawn_scoped(scope, move || queue.work());
            workers.push(spawned.map_err(|_| Error::Thread)?);
        }
        let mut decoder = Decoder::new(&limits);
        decoder.workers = Some(Workers {
            queue: Arc::clone(&queue),
            // A frame for each worker, and those read ahead of their painting.
            window: threads.get() + 2,
            pending: 0,
        });
        let result = body(&mut decoder);
        drop(decoder);
        drop(stop);
        let joined = workers.into_iter().all(|w| w.join().is_ok());
        joined.then_some(result).ok_or(Error::Thread)
    })
}

/// Stops the workers when dropped.
struct Stop<'a>(&'a Queue);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.stop(Error::Thread);
    }
}

/// A decoder's side of its worker threads.
#[derive(Debug)]
pub(super) struct Workers {
    pub(super) queue: Arc<Queue>,
    /// How many frames may be with the workers, or finished and not counted yet, at once.
    pub(super) window: usize,
    /// How many are.
    pub(super) pending: usize,
}

#[cfg(test)]
mod tests;
