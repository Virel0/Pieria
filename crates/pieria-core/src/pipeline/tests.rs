use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;

/// Batches of `items` items, whatever their size.
fn items<T>(items: usize) -> Batch<T> {
    Batch {
        items,
        bytes: usize::MAX,
        weigh: |_| 0,
    }
}

/// A reading stage that sends 0 to `count` - 1, then fails with `end` if given.
fn numbers(count: u32, end: Option<Error>) -> impl FnOnce(&mut Feed<'_, u32>) -> Result<(), Error> {
    move |feed| {
        for n in 0..count {
            if !feed.send(n) {
                return Ok(());
            }
        }
        end.map_or(Ok(()), Err)
    }
}

#[test]
fn reading_ahead_gives_every_item_in_order_then_the_error() {
    let all = read_ahead(items(7), numbers(1000, None), |drain| {
        drain.collect::<Result<Vec<_>, _>>()
    });
    assert_eq!(all, Ok(Ok((0..1000).collect())));
    let failed = Error::Truncated { at: 7 };
    let got = read_ahead(items(3), numbers(10, Some(failed.clone())), |drain| {
        drain.collect::<Vec<_>>()
    })
    .unwrap();
    assert_eq!(got.len(), 11);
    assert_eq!(got[9], Ok(9));
    assert_eq!(got[10], Err(failed));
}

#[test]
fn a_batch_is_handed_over_at_its_size_in_bytes() {
    let sizes = [3usize, 900, 10, 2000, 1, 1, 5000, 7];
    let got = read_ahead(
        Batch {
            items: 100,
            bytes: 1000,
            weigh: Vec::len,
        },
        |feed| {
            for n in sizes {
                feed.send(vec![0u8; n]);
            }
            Ok(())
        },
        |drain| drain.map(|v| v.unwrap().len()).collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(got, sizes);
}

#[test]
fn reading_stops_when_the_calling_thread_does() {
    let sent = AtomicUsize::new(0);
    let first = read_ahead(
        items(2),
        |feed| {
            // Without being told to stop, this would run for ever.
            for n in 0u64.. {
                if !feed.send(n) {
                    return Ok(());
                }
                sent.fetch_add(1, Ordering::Relaxed);
            }
            Ok(())
        },
        |drain| drain.take(3).collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(first, [Ok(0), Ok(1), Ok(2)]);
    // What was read but not taken is at most the batches waiting and the one being filled.
    assert!(sent.load(Ordering::Relaxed) <= 4 + 2 * READY + 2);
}

#[test]
fn a_reading_thread_that_panics_ends_the_items_with_an_error() {
    let got = read_ahead(
        items(1),
        |feed: &mut Feed<'_, u32>| {
            feed.send(1);
            panic!("a fault in the reading stage");
        },
        |drain| drain.collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(got, [Ok(1), Err(Error::Thread)]);
}

#[test]
fn buffers_handed_back_are_reused_by_the_reading_thread() {
    let reused = read_ahead(
        Batch {
            items: 100,
            bytes: 1,
            weigh: Vec::len,
        },
        |feed| {
            let mut reused = 0;
            let mut seen = Vec::new();
            for _ in 0..20 {
                let buffer = buffers::take(100_000);
                let at = buffer.as_ptr() as usize;
                if seen.contains(&at) {
                    reused += 1;
                }
                seen.push(at);
                if !feed.send(buffer) {
                    break;
                }
            }
            feed.send(vec![reused]);
            Ok(())
        },
        |drain| {
            let mut last = Vec::new();
            while let Some(buffer) = drain.next() {
                last = buffer.unwrap();
                if last.len() > 1 {
                    drain.give(std::mem::take(&mut last));
                    // Time for the reading thread to take it before its next buffer.
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            last
        },
    )
    .unwrap();
    assert!(reused[0] > 0, "no buffer came back");
}

/// Squares each job, after a pause that varies so workers finish out of order.
fn slow_square(_: &mut (), n: u32) -> u64 {
    std::thread::sleep(Duration::from_micros(u64::from((n * 7919) % 13) * 50));
    u64::from(n) * u64::from(n)
}

#[test]
fn results_come_in_the_order_of_the_jobs_on_any_number_of_threads() {
    let expected: Vec<u64> = (0..300u64).map(|n| n * n).collect();
    for threads in [1, 2, 3, 8] {
        let got = ordered(
            Threads::new(threads),
            numbers(300, None),
            || (),
            slow_square,
            |results| results.collect::<Result<Vec<_>, _>>(),
        );
        assert_eq!(got, Ok(Ok(expected.clone())), "{threads} threads");
    }
}

#[test]
fn each_worker_keeps_its_own_state() {
    let workers = AtomicUsize::new(0);
    let got = ordered(
        Threads::new(3),
        numbers(100, None),
        || (workers.fetch_add(1, Ordering::Relaxed), 0u32),
        |(id, done): &mut (usize, u32), _| {
            *done += 1;
            (*id, *done)
        },
        |results| results.map(Result::unwrap).collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(workers.load(Ordering::Relaxed), 3);
    // Each worker counted the jobs it did, 1, 2, 3 and on, and no others.
    let mut counts = vec![Vec::new(); 3];
    for (id, done) in got {
        counts[id].push(done);
    }
    for mut c in counts {
        c.sort_unstable();
        assert!(c.iter().copied().eq(1..=c.len() as u32));
    }
}

#[test]
fn the_reading_error_comes_after_every_result_before_it() {
    let failed = Error::Invalid {
        at: 3,
        what: "test",
    };
    let got = ordered(
        Threads::new(4),
        numbers(50, Some(failed.clone())),
        || (),
        slow_square,
        |results| results.collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(got.len(), 51);
    assert!(
        got[..50]
            .iter()
            .enumerate()
            .all(|(n, r)| *r == Ok((n * n) as u64))
    );
    assert_eq!(got[50], Err(failed));
}

#[test]
fn a_worker_that_panics_costs_its_job_only() {
    let got = ordered(
        Threads::new(3),
        numbers(40, None),
        || (),
        |(), n| {
            assert_ne!(n, 17, "a fault in one job");
            n
        },
        |results| results.collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(got.len(), 40);
    assert_eq!(got[17], Err(Error::Thread));
    assert!(
        got.iter()
            .enumerate()
            .all(|(n, r)| n == 17 || *r == Ok(n as u32))
    );
}

#[test]
fn when_every_worker_has_gone_the_results_end_with_an_error() {
    let got = ordered(
        Threads::new(2),
        numbers(1000, None),
        || (),
        |(), n: u32| -> u32 { panic!("a fault in job {n}") },
        |results| results.take(20).collect::<Vec<_>>(),
    )
    .unwrap();
    assert!(!got.is_empty());
    assert!(got.iter().all(|r| *r == Err(Error::Thread)));
}

#[test]
fn jobs_in_hand_stay_bounded_and_stopping_early_ends_every_thread() {
    let alive = AtomicUsize::new(0);
    let most = AtomicUsize::new(0);
    let threads = 3;
    let taken = ordered(
        Threads::new(threads),
        |feed| {
            for n in 0u32.. {
                let now = alive.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                if !feed.send(n) {
                    return Ok(());
                }
            }
            Ok(())
        },
        || (),
        slow_square,
        |results| {
            let mut taken = 0;
            for r in results.take(200) {
                r.unwrap();
                alive.fetch_sub(1, Ordering::SeqCst);
                taken += 1;
            }
            taken
        },
    )
    .unwrap();
    assert_eq!(taken, 200);
    // Two per worker waiting in line, the job being sent, and the result being taken.
    assert!(most.load(Ordering::SeqCst) <= 2 * threads + 2, "{most:?}");
}

#[test]
fn thread_counts_stay_within_one_and_the_most() {
    assert_eq!(Threads::new(0), Threads::ONE);
    assert_eq!(Threads::new(5).get(), 5);
    assert_eq!(Threads::new(1000).get(), Threads::MAX);
    assert!((1..=Threads::DEFAULT_MAX).contains(&Threads::default().get()));
}
