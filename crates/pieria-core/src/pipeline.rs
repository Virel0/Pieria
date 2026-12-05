//! A job's stages on threads of their own, as `docs/decisions/threads.md` lays out: a reading
//! thread that hands what it reads to the calling thread ([`read_ahead`]), and the same with
//! worker threads between them that each take a job and hand back its result, which the calling
//! thread receives in the jobs' order ([`ordered`]).
//!
//! Threads are scoped to the call, so they may borrow the caller's data, and every one is
//! joined before the call returns. Queues hold a few items or batches per thread, so memory
//! stays bounded however much is read. The calling thread sees the items or results in order, then the reading
//! thread's error if it failed; a thread that stops unexpectedly shows up as [`Error::Thread`]
//! there instead of a panic in the caller.

use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, ScopedJoinHandle};

use crate::{Error, Threads, buffers};

/// The most buffers waiting to go back to a reading thread; more are freed instead.
const BACK: usize = 32;

/// The most batches [`read_ahead`] holds ready for the calling thread.
const READY: usize = 2;

/// How [`read_ahead`] groups items: it hands a batch over once it holds `items` items or
/// `bytes` bytes by `weigh`, whichever comes first. Handing items over one at a time wakes a
/// thread for each; a batch keeps both threads busy for longer at a time, at the cost of the
/// memory it holds.
#[derive(Debug, Clone, Copy)]
pub struct Batch<T> {
    /// The most items in a batch.
    pub items: usize,
    /// The most bytes in a batch, by `weigh`; the item that reaches it is the last.
    pub bytes: usize,
    /// How many bytes an item holds.
    pub weigh: fn(&T) -> usize,
}

/// What a reading thread sends: an item, or the end of the items and how reading ended.
enum Message<T> {
    Item(T),
    End(Result<(), Error>),
}

/// The reading thread's side of a pipeline: where it puts what it reads, in order.
pub struct Feed<'a, T> {
    put: &'a mut dyn FnMut(T) -> bool,
}

impl<T> Feed<'_, T> {
    /// Hands `item` on, waiting while the queue is full. False once the calling thread has
    /// stopped taking items, when reading should stop.
    pub fn send(&mut self, item: T) -> bool {
        (self.put)(item)
    }
}

/// The calling thread's side of [`read_ahead`]: the items in the order they were read, then
/// the reading's error if it failed, or [`Error::Thread`] if the reading thread stopped
/// unexpectedly.
pub struct Drain<T> {
    rx: Receiver<Message<Vec<T>>>,
    /// What is left of the batch being taken.
    batch: std::vec::IntoIter<T>,
    back: SyncSender<Vec<u8>>,
    ended: bool,
}

impl<T> Drain<T> {
    /// Hands `buffer` back to the reading thread, whose [`buffers::take`] may reuse it.
    pub fn give(&self, buffer: Vec<u8>) {
        // A full queue means the reading thread has plenty; this one is freed.
        let _ = self.back.try_send(buffer);
    }
}

impl<T> Iterator for Drain<T> {
    type Item = Result<T, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(item) = self.batch.next() {
                return Some(Ok(item));
            }
            if self.ended {
                return None;
            }
            let message = self.rx.recv();
            match ended(message, &mut self.ended)? {
                Ok(batch) => self.batch = batch.into_iter(),
                Err(e) => return Some(Err(e)),
            }
        }
    }
}

/// The calling thread's side of [`ordered`]: each job's result in the order the jobs were
/// read, then the reading's error if it failed. A job whose worker stopped unexpectedly gives
/// [`Error::Thread`] in its place.
pub struct Results<O> {
    rx: Receiver<Message<Receiver<O>>>,
    ended: bool,
}

impl<O> Iterator for Results<O> {
    type Item = Result<O, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.ended {
            return None;
        }
        let message = self.rx.recv();
        let result = ended(message, &mut self.ended)?;
        Some(result.and_then(|one| one.recv().map_err(|_| Error::Thread)))
    }
}

/// What the calling thread makes of a message, marking the end where it is one.
fn ended<T>(
    message: Result<Message<T>, mpsc::RecvError>,
    ended: &mut bool,
) -> Option<Result<T, Error>> {
    match message {
        Ok(Message::Item(item)) => return Some(Ok(item)),
        Ok(Message::End(Ok(()))) => {}
        Ok(Message::End(Err(e))) => {
            *ended = true;
            return Some(Err(e));
        }
        // The reading thread went without saying how reading ended: it panicked.
        Err(mpsc::RecvError) => {
            *ended = true;
            return Some(Err(Error::Thread));
        }
    }
    *ended = true;
    None
}

/// Runs `read` on a thread of its own while `take` takes what it reads on the calling thread,
/// handed over in batches as `batch` says, with at most two batches waiting. Buffers `take`
/// hands back through [`Drain::give`] go to the reading thread's [`buffers`] as it reads on.
/// Fails with [`Error::Thread`], without calling `take`, if the thread can't be started.
pub fn read_ahead<T: Send, R>(
    batch: Batch<T>,
    read: impl FnOnce(&mut Feed<'_, T>) -> Result<(), Error> + Send,
    take: impl FnOnce(&mut Drain<T>) -> R,
) -> Result<R, Error> {
    thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel(READY);
        let (back, returned) = mpsc::sync_channel::<Vec<u8>>(BACK);
        let reader = thread::Builder::new()
            .spawn_scoped(scope, move || {
                let mut filling = Vec::new();
                let result = {
                    let mut bytes = 0usize;
                    let mut put = |item| {
                        bytes = bytes.saturating_add((batch.weigh)(&item));
                        filling.push(item);
                        if filling.len() < batch.items && bytes < batch.bytes {
                            return true;
                        }
                        bytes = 0;
                        returned.try_iter().for_each(buffers::give);
                        tx.send(Message::Item(std::mem::take(&mut filling))).is_ok()
                    };
                    read(&mut Feed { put: &mut put })
                };
                // The calling thread may have stopped; then nobody needs to know.
                if !filling.is_empty() {
                    let _ = tx.send(Message::Item(filling));
                }
                let _ = tx.send(Message::End(result));
            })
            .map_err(|_| Error::Thread)?;
        let mut drain = Drain {
            rx,
            batch: Vec::new().into_iter(),
            back,
            ended: false,
        };
        let taken = take(&mut drain);
        // Dropping the queue's end tells the reading thread to stop.
        drop(drain);
        // A panic there has already reached `take` as `Error::Thread`, or doesn't matter now.
        let _ = reader.join();
        Ok(taken)
    })
}

/// Runs `read` on a thread of its own, `work` on each job it reads on `threads` worker threads,
/// each with its own state from `worker`, and `take` on the calling thread, which receives the
/// results in the order the jobs were read. At most about two jobs per worker are in hand at
/// once. Fails with [`Error::Thread`], without calling `take`, if a thread can't be started.
pub fn ordered<J: Send, O: Send, W, R>(
    threads: Threads,
    read: impl FnOnce(&mut Feed<'_, J>) -> Result<(), Error> + Send,
    worker: impl Fn() -> W + Sync,
    work: impl Fn(&mut W, J) -> O + Sync,
    take: impl FnOnce(&mut Results<O>) -> R,
) -> Result<R, Error> {
    let count = threads.get();
    thread::scope(|scope| {
        let (jobs, queue) = mpsc::sync_channel::<(J, SyncSender<O>)>(count);
        let mut handles = Vec::with_capacity(count + 1);
        if spawn_workers(scope, count, queue, &worker, &work, &mut handles).is_err() {
            drop(jobs);
            join_all(handles);
            return Err(Error::Thread);
        }
        let (tx, rx) = mpsc::sync_channel(2 * count);
        let reader = thread::Builder::new().spawn_scoped(scope, move || {
            let result = {
                let mut put = |job| {
                    let (out, result) = mpsc::sync_channel(1);
                    // The result's place in line first, so results come in the jobs' order.
                    tx.send(Message::Item(result)).is_ok() && jobs.send((job, out)).is_ok()
                };
                read(&mut Feed { put: &mut put })
            };
            let _ = tx.send(Message::End(result));
        });
        match reader {
            Ok(handle) => handles.push(handle),
            // The job queue went with the reading thread's closure, so the workers stop.
            Err(_) => {
                join_all(handles);
                return Err(Error::Thread);
            }
        }
        let mut results = Results { rx, ended: false };
        let taken = take(&mut results);
        drop(results);
        // A panic in a thread has already reached `take` as `Error::Thread`, or doesn't matter.
        join_all(handles);
        Ok(taken)
    })
}

/// Starts `count` workers on `queue`, each running `work` with its own state from `worker`.
fn spawn_workers<'scope, J: Send + 'scope, O: Send + 'scope, W>(
    scope: &'scope thread::Scope<'scope, '_>,
    count: usize,
    queue: Receiver<(J, SyncSender<O>)>,
    worker: &'scope (impl Fn() -> W + Sync),
    work: &'scope (impl Fn(&mut W, J) -> O + Sync),
    handles: &mut Vec<ScopedJoinHandle<'scope, ()>>,
) -> Result<(), Error> {
    // Shared by the workers alone, so the queue closes once every worker has gone.
    let queue = Arc::new(Mutex::new(queue));
    for _ in 0..count {
        let queue = Arc::clone(&queue);
        let handle = thread::Builder::new()
            .spawn_scoped(scope, move || {
                let mut state = worker();
                while let Some((job, out)) = next_job(&queue) {
                    // The calling thread may have stopped taking results.
                    let _ = out.send(work(&mut state, job));
                }
            })
            .map_err(|_| Error::Thread)?;
        handles.push(handle);
    }
    Ok(())
}

/// The next job from the queue the workers share, or `None` once it's closed and empty.
fn next_job<J>(queue: &Mutex<Receiver<J>>) -> Option<J> {
    // A worker that panicked never did so holding the lock, as `recv` doesn't panic.
    let queue = queue
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    queue.recv().ok()
}

/// Waits for every thread in `handles`, after a thread couldn't be started or the job is done.
fn join_all(handles: Vec<ScopedJoinHandle<'_, ()>>) {
    for handle in handles {
        let _ = handle.join();
    }
}

#[cfg(test)]
mod tests;
