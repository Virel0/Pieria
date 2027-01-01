use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Queue, Waits};

/// A picture standing in: its place in decoding order, whether it predicts from no other, and
/// a count it adds to when dropped.
struct Pic(u32, bool, Option<Arc<AtomicUsize>>);

impl Waits for Pic {
    fn alone(&self) -> bool {
        self.1
    }

    fn index(&self) -> u64 {
        u64::from(self.0)
    }
}

impl Drop for Pic {
    fn drop(&mut self) {
        if let Some(n) = &self.2 {
            n.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn queue_of(pics: &[(u32, bool)]) -> Queue<Pic> {
    let q = Queue::new(usize::MAX, true);
    q.join();
    for &(n, alone) in pics {
        assert!(q.push(Pic(n, alone, None)));
    }
    q
}

fn taken(q: &Queue<Pic>) -> Option<(u32, bool)> {
    q.take().map(|(p, ahead)| (p.0, ahead))
}

#[test]
fn pictures_leave_in_the_order_they_came() {
    let q = queue_of(&[(0, false), (1, false), (2, false)]);
    q.close();
    let order: Vec<_> = std::iter::from_fn(|| taken(&q)).collect();
    assert_eq!(order, [(0, false), (1, false), (2, false)]);
}

#[test]
fn a_picture_alone_at_the_front_is_in_its_turn() {
    let q = queue_of(&[(0, true), (1, false)]);
    assert_eq!(taken(&q), Some((0, false)));
    assert_eq!(taken(&q), Some((1, false)));
}

#[test]
fn a_picture_alone_leaves_ahead_of_its_turn_and_only_one_at_a_time() {
    let q = queue_of(&[(0, false), (1, false), (2, true), (3, false), (4, true)]);
    assert_eq!(taken(&q), Some((2, true)));
    // While it is being decoded the others go in order, the second such picture too.
    assert_eq!(taken(&q), Some((0, false)));
    assert_eq!(taken(&q), Some((1, false)));
    // Its turn has come: the next such picture may go ahead.
    assert_eq!(taken(&q), Some((4, true)));
    assert_eq!(taken(&q), Some((3, false)));
    q.close();
    assert_eq!(taken(&q), None);
}

#[test]
fn a_second_picture_alone_waits_its_turn_while_one_is_ahead() {
    let q = queue_of(&[(0, false), (1, true), (2, true)]);
    assert_eq!(taken(&q), Some((1, true)));
    assert_eq!(taken(&q), Some((0, false)));
    // Now at the front, it is in its turn, and leaves the place ahead taken.
    assert_eq!(taken(&q), Some((2, false)));
}

#[test]
fn pictures_waiting_when_the_last_worker_stops_are_dropped_and_no_more_are_taken() {
    let dropped = Arc::new(AtomicUsize::new(0));
    let q = Queue::new(usize::MAX, true);
    q.join();
    q.join();
    for n in 0..3 {
        assert!(q.push(Pic(n, false, Some(Arc::clone(&dropped)))));
    }
    q.leave();
    assert_eq!(dropped.load(Ordering::Relaxed), 0);
    q.leave();
    assert_eq!(dropped.load(Ordering::Relaxed), 3);
    assert!(!q.push(Pic(3, false, Some(Arc::clone(&dropped)))));
    assert_eq!(dropped.load(Ordering::Relaxed), 4);
}

#[test]
fn a_worker_waiting_is_woken_by_a_picture_and_by_the_end() {
    let q = Arc::new(queue_of(&[]));
    let worker = {
        let q = Arc::clone(&q);
        std::thread::spawn(move || (taken(&q), taken(&q)))
    };
    assert!(q.push(Pic(7, false, None)));
    q.close();
    assert_eq!(worker.join().unwrap(), (Some((7, false)), None));
}

#[test]
fn no_more_pictures_are_taken_than_may_be_out_until_one_is_back() {
    let q = Arc::new(Queue::new(2, true));
    q.join();
    for n in 0..4 {
        assert!(q.push(Pic(n, false, None)));
    }
    assert_eq!(taken(&q), Some((0, false)));
    assert_eq!(taken(&q), Some((1, false)));
    let worker = {
        let q = Arc::clone(&q);
        std::thread::spawn(move || taken(&q))
    };
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(
        !worker.is_finished(),
        "a third picture is taken with two out"
    );
    q.back(Some(0));
    assert_eq!(worker.join().unwrap(), Some((2, false)));
}

#[test]
fn the_picture_ahead_counts_as_out_until_its_turn_though_it_is_back() {
    let q = Queue::new(2, true);
    q.join();
    for (n, alone) in [(0, false), (1, false), (2, false), (3, true)] {
        assert!(q.push(Pic(n, alone, None)));
    }
    assert_eq!(taken(&q), Some((3, true)));
    assert_eq!(taken(&q), Some((0, false)));
    // Back ahead of its turn, it still holds its samples: one other picture at a time.
    q.back(Some(3));
    q.back(Some(0));
    assert_eq!(taken(&q), Some((1, false)));
    q.back(Some(1));
    assert_eq!(taken(&q), Some((2, false)));
    // Every picture before it is taken: it is out no longer, and 2 alone is.
    q.close();
    assert_eq!(taken(&q), None);
    let state = q.lock();
    assert_eq!((state.out, state.ahead.is_none()), (1, true));
}

#[test]
fn closing_lets_the_workers_take_what_is_left_with_nothing_back() {
    let q = Queue::new(1, true);
    q.join();
    for n in 0..3 {
        assert!(q.push(Pic(n, false, None)));
    }
    assert_eq!(taken(&q), Some((0, false)));
    q.close();
    assert_eq!(taken(&q), Some((1, false)));
    assert_eq!(taken(&q), Some((2, false)));
    assert_eq!(taken(&q), None);
}

#[test]
fn a_queue_that_leads_none_keeps_the_order() {
    let q = Queue::new(usize::MAX, false);
    q.join();
    for (n, alone) in [(0, false), (1, true), (2, false)] {
        assert!(q.push(Pic(n, alone, None)));
    }
    assert_eq!(taken(&q), Some((0, false)));
    assert_eq!(taken(&q), Some((1, false)));
    assert_eq!(taken(&q), Some((2, false)));
}
