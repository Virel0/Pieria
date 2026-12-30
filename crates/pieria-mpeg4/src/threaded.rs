//! The worker threads (`docs/decisions/threads.md`): each decodes a picture at a time, in the order
//! they were coded, waiting only for the rows of other pictures its own are predicted from.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use pieria_core::{Error, Limits, Threads};

use crate::decoder::Decoder;
use crate::pictures::{Work, decode};

/// The worker threads of a decoder.
#[derive(Debug)]
pub(crate) struct Workers {
    /// For tests: the next picture's worker panics.
    #[cfg(test)]
    pub(crate) panic_next: bool,
    count: usize,
    work: Sender<Work>,
}

impl Workers {
    fn new(count: usize, work: Sender<Work>) -> Self {
        Self {
            #[cfg(test)]
            panic_next: false,
            count,
            work,
        }
    }

    /// How many threads there are.
    pub(crate) fn count(&self) -> usize {
        self.count
    }

    /// Has a picture decoded.
    pub(crate) fn send(&self, work: Work) -> Result<(), Error> {
        self.work.send(work).map_err(|_| Error::Thread)
    }
}

/// Runs `body` with a decoder that works on `threads` threads besides the calling one, within
/// `limits`; every number of threads gives the same frames and the same errors. With one, none is
/// started. Fails with [`Error::Thread`] if a thread can't be started or stops unexpectedly.
pub fn decode_threaded<R>(
    threads: Threads,
    limits: Limits,
    body: impl FnOnce(&mut Decoder) -> R,
) -> Result<R, Error> {
    let count = threads.get();
    if count <= 1 {
        return Ok(body(&mut Decoder::new(limits)));
    }
    std::thread::scope(|scope| {
        // No more pictures are sent than may wait to be given out ([`crate::pictures::Pictures`]).
        let (work, queue) = mpsc::channel::<Work>();
        let queue = Arc::new(Mutex::new(queue));
        let mut handles = Vec::new();
        for _ in 0..count {
            let queue = Arc::clone(&queue);
            match std::thread::Builder::new().spawn_scoped(scope, move || run(&queue)) {
                Ok(h) => handles.push(h),
                Err(_) => break,
            }
        }
        let started = handles.len() == count;
        let result =
            started.then(|| body(&mut Decoder::with(limits, Some(Workers::new(count, work)))));
        // The decoder, holding the work queue's sender, is gone: the threads stop.
        let joined = handles.into_iter().all(|h| h.join().is_ok());
        match result {
            Some(r) if joined => Ok(r),
            _ => Err(Error::Thread),
        }
    })
}

/// A thread: decodes pictures until the queue closes. One whose decoding panics, which the lints
/// keep out of Pieria's code, is given up, so that no thread waits for it and the decoder fails.
fn run(queue: &Mutex<Receiver<Work>>) {
    let mut levels = Vec::new();
    loop {
        let work = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(work) = work else {
            return;
        };
        let frame = Arc::clone(&work.frame);
        let decoded = std::panic::AssertUnwindSafe(|| decode(work, &mut levels));
        if std::panic::catch_unwind(decoded).is_err() {
            frame.fail();
        }
    }
}
