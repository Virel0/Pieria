//! Running a batch of independent frames on several threads (`docs/decisions/threads.md`): the
//! batch is cut into equal runs in order, each run on a thread of its own (the first on the
//! calling thread), and the results come back in the batch's order, the same whatever thread
//! made them. A run whose thread can't be started runs on the calling thread instead.

use std::ops::Range;
use std::thread;

/// Calls `run` on `threads` runs of `0..count` at once, and gives their results in order.
pub(crate) fn runs<R: Send>(
    count: usize,
    threads: usize,
    run: impl Fn(Range<usize>) -> Vec<R> + Sync,
) -> Vec<R> {
    let share = count.div_ceil(threads.max(1)).max(1);
    let ranges: Vec<Range<usize>> = (0..count)
        .step_by(share)
        .map(|s| s..(s + share).min(count))
        .collect();
    let Some((first, rest)) = ranges.split_first() else {
        return Vec::new();
    };
    let run = &run;
    thread::scope(|scope| {
        let handles: Vec<_> = rest
            .iter()
            .map(|r| {
                let r = r.clone();
                let started = thread::Builder::new().spawn_scoped(scope, {
                    let r = r.clone();
                    move || run(r)
                });
                (r, started)
            })
            .collect();
        let mut out = run(first.clone());
        for (r, started) in handles {
            let part = match started {
                Ok(handle) => handle.join().unwrap_or_else(|_| run(r)),
                Err(_) => run(r),
            };
            out.extend(part);
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_come_back_in_order_on_any_number_of_threads() {
        for threads in [1, 2, 3, 8, 40] {
            let out = runs(23, threads, |r| r.map(|i| i * i).collect());
            assert_eq!(out, (0..23).map(|i| i * i).collect::<Vec<_>>());
        }
        assert!(runs(0, 4, |r| r.collect::<Vec<_>>()).is_empty());
    }
}
