//! Encoding a batch of frames on several threads (`docs/decisions/threads.md`): each worker
//! takes an equal run of the frames in order, so reading the workers' frames one worker after
//! another gives them in the stream's order. A worker whose thread can't be started encodes its
//! share on the calling thread instead.

use std::thread;

use pieria_core::Error;

use super::frame::{Job, Worker};

/// Encodes `job`'s frames, sharing them among `workers`, one thread each beyond the first,
/// which runs on the calling thread.
pub(crate) fn encode(workers: &mut [Worker], job: &Job<'_>) -> Result<(), Error> {
    let threads = workers.len().max(1);
    let share = job.count.div_ceil(threads);
    let range = |w: usize| ((w * share).min(job.count), ((w + 1) * share).min(job.count));
    let Some((mine, others)) = workers.split_first_mut() else {
        return Ok(());
    };
    if others.is_empty() || job.count < 2 {
        mine.encode(job, 0, job.count);
        // Workers past the first hold nothing.
        for w in others {
            w.encode(job, 0, 0);
        }
        return Ok(());
    }
    let unstarted = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(others.len());
        let mut unstarted = Vec::new();
        for (i, worker) in others.iter_mut().enumerate() {
            let (from, to) = range(i + 1);
            let started =
                thread::Builder::new().spawn_scoped(scope, move || worker.encode(job, from, to));
            match started {
                Ok(handle) => handles.push(handle),
                Err(_) => unstarted.push(i + 1),
            }
        }
        let (from, to) = range(0);
        mine.encode(job, from, to);
        let joined = handles.into_iter().all(|h| h.join().is_ok());
        if joined {
            Ok(unstarted)
        } else {
            Err(Error::Thread)
        }
    })?;
    for i in unstarted {
        let (from, to) = range(i);
        if let Some(worker) = workers.get_mut(i) {
            worker.encode(job, from, to);
        }
    }
    Ok(())
}
