//! B pictures decoded on worker threads (`docs/decisions/threads.md`): nothing predicts from
//! a B picture, so a worker decodes it whole while the calling thread decodes the next
//! anchor, and the calling thread gives the pictures out in order.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use pieria_core::{Error, Limits, Threads};

use crate::decoder::Decoder;
use crate::order::{Done, Scratch, Work, run};

/// The worker threads of a decoder.
#[derive(Debug)]
pub(crate) struct Workers {
    jobs: Sender<(u64, Work)>,
    /// Each picture decoded, or `None` from a worker that stopped unexpectedly.
    done: Receiver<Option<(u64, Done)>>,
    /// Pictures decoded that weren't the one waited for.
    held: HashMap<u64, Done>,
    count: usize,
}

impl Workers {
    /// How many workers there are.
    pub(crate) fn count(&self) -> usize {
        self.count
    }

    /// Hands picture `id` to a worker. Gives the work back where there is none to take it.
    pub(crate) fn submit(&mut self, id: u64, work: Work) -> Result<Option<Work>, Error> {
        match self.jobs.send((id, work)) {
            Ok(()) => Ok(None),
            Err(_) => Err(Error::Thread),
        }
    }

    /// A picture a worker has decoded, with its number: any that is ready, or with `wait` the
    /// next to be. None where none is ready and it isn't waited for.
    pub(crate) fn collect(&mut self, wait: bool) -> Result<Option<(u64, Done)>, Error> {
        if let Some(&id) = self.held.keys().next() {
            return Ok(self.held.remove(&id).map(|done| (id, done)));
        }
        let got = if wait {
            self.done.recv().map_err(|_| Error::Thread)?
        } else {
            match self.done.try_recv() {
                Ok(got) => got,
                Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(mpsc::TryRecvError::Disconnected) => return Err(Error::Thread),
            }
        };
        got.map(Some).ok_or(Error::Thread)
    }
}

/// How many threads VC-1 decodes on where the caller gives no count: the calling thread and
/// two workers, as streams have at most a few B pictures between anchors, or what the
/// processor offers if that is less.
pub fn default_threads() -> Threads {
    Threads::new(std::thread::available_parallelism().map_or(1, |n| n.get().min(3)))
}

/// Runs `body` with a decoder whose B pictures are decoded on `threads` - 1 worker threads,
/// within `limits`; every thread count gives the same pictures and the same errors. With one
/// thread none is started. Fails with [`Error::Thread`] if a thread can't be started or stops
/// unexpectedly.
pub fn decode_threaded<R>(
    threads: Threads,
    limits: Limits,
    body: impl FnOnce(&mut Decoder) -> R,
) -> Result<R, Error> {
    let count = threads.get().saturating_sub(1);
    if count == 0 {
        return Ok(body(&mut Decoder::new(limits)));
    }
    std::thread::scope(|scope| {
        let (jobs, queue) = mpsc::channel::<(u64, Work)>();
        let queue = Arc::new(Mutex::new(queue));
        let (finished, done) = mpsc::channel::<Option<(u64, Done)>>();
        let mut started = 0;
        for _ in 0..count {
            let (queue, finished) = (Arc::clone(&queue), finished.clone());
            let spawned =
                std::thread::Builder::new().spawn_scoped(scope, move || work(&queue, &finished));
            if spawned.is_err() {
                break;
            }
            started += 1;
        }
        drop(finished);
        if started != count {
            drop(jobs);
            return Err(Error::Thread);
        }
        let mut decoder = Decoder::new(limits);
        decoder.order.workers = Some(Workers {
            jobs,
            done,
            held: HashMap::new(),
            count,
        });
        let result = body(&mut decoder);
        // Dropping the decoder closes the jobs' channel, which ends the workers.
        drop(decoder);
        Ok(result)
    })
}

/// A worker: decodes the pictures handed to it until there are no more. A panic while
/// decoding is reported as a `None`, which the decoder turns into [`Error::Thread`].
fn work(queue: &Mutex<Receiver<(u64, Work)>>, finished: &Sender<Option<(u64, Done)>>) {
    let mut scratch = Scratch::default();
    loop {
        let job = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok((id, work)) = job else {
            return;
        };
        let decoded =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(work, &mut scratch)));
        let stop = decoded.is_err();
        if finished.send(decoded.ok().map(|done| (id, done))).is_err() || stop {
            return;
        }
    }
}
