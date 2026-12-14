//! Running a frame's independent jobs (its tiles, its 64 × 64 blocks' CDEF errors, its
//! restoration units) on several threads (`docs/decisions/threads.md`): each thread, the
//! calling one among them, takes the next job not yet taken, and the results come back in the
//! jobs' order, the same whatever thread made them. A job whose thread couldn't be started or
//! stopped before giving its result is run again on the calling thread.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// `job(0)` to `job(count - 1)` on up to `threads` threads, in order.
pub(crate) fn map<T: Send>(
    count: usize,
    threads: usize,
    job: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    let threads = threads.min(count);
    if threads <= 1 {
        return (0..count).map(job).collect();
    }
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<T>>> = (0..count).map(|_| Mutex::new(None)).collect();
    let work = || {
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(slot) = slots.get(i) else {
                break;
            };
            let out = job(i);
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(out);
            }
        }
    };
    thread::scope(|scope| {
        let handles: Vec<_> = (1..threads)
            .filter_map(|_| thread::Builder::new().spawn_scoped(scope, work).ok())
            .collect();
        work();
        for handle in handles {
            // A thread that stopped early left its job's slot empty, which is run again below.
            let _ = handle.join();
        }
    });
    slots
        .into_iter()
        .enumerate()
        .map(|(i, slot)| slot.into_inner().ok().flatten().unwrap_or_else(|| job(i)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_come_back_in_order_on_any_number_of_threads() {
        for threads in [0, 1, 2, 3, 8, 40] {
            let out = map(23, threads, |i| i * i);
            assert_eq!(out, (0..23).map(|i| i * i).collect::<Vec<_>>());
        }
        assert!(map(0, 4, |i| i).is_empty());
    }

    #[test]
    fn jobs_of_uneven_lengths_are_shared() {
        // Every job runs once, whichever thread takes it.
        let runs = AtomicUsize::new(0);
        let out = map(50, 4, |i| {
            runs.fetch_add(1, Ordering::Relaxed);
            (0..(i % 7) * 10_000).fold(i as u64, |a, b| a.wrapping_mul(31).wrapping_add(b as u64))
        });
        assert_eq!(runs.load(Ordering::Relaxed), 50);
        assert_eq!(
            out,
            map(50, 1, |i| (0..(i % 7) * 10_000).fold(i as u64, |a, b| a
                .wrapping_mul(31)
                .wrapping_add(b as u64)))
        );
    }
}
