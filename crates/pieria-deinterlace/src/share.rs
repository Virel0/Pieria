//! A picture's lines shared among threads.

use std::sync::Mutex;
use std::thread;

use pieria_core::Error;

/// Has `work` done on every one of `shares`, a thread each: the calling thread takes what those
/// started leave, and all of them where none starts.
pub(crate) fn among<S: Send>(shares: Vec<S>, work: impl Fn(S) + Sync) -> Result<(), Error> {
    let others = shares.len().saturating_sub(1);
    let left = Mutex::new(shares);
    let work = || {
        let next = || left.lock().ok().and_then(|mut left| left.pop());
        while let Some(share) = next() {
            work(share);
        }
    };
    let done = thread::scope(|scope| {
        let start = |_| thread::Builder::new().spawn_scoped(scope, work).ok();
        let started: Vec<_> = (0..others).filter_map(start).collect();
        work();
        started.into_iter().all(|handle| handle.join().is_ok())
    });
    done.then_some(()).ok_or(Error::Thread)
}
