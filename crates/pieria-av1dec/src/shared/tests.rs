use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, mpsc};

use super::*;

/// The numbers from 1 to `n`.
fn count(n: usize) -> Vec<u16> {
    (1..=n as u16).collect()
}

#[test]
fn numbers_go_from_the_writer_to_the_readers_in_order() {
    let mut rest = Rest::new(vec![9u16; 6], None);
    let filled = rest.shared();
    assert!(filled.filled().is_empty(), "nothing is final yet");
    rest.copy_from_slice(&count(6));
    rest.publish(2);
    let first = filled.filled();
    assert_eq!((first, &*rest), (&[1, 2][..], &[3, 4, 5, 6][..]));
    // What was published stays while the rest is written.
    rest[0] = 30;
    rest.publish(1);
    assert_eq!((first, filled.filled()), (&[1, 2][..], &[1, 2, 30][..]));
    // Past the end, as many as there are.
    rest.publish(100);
    assert!(rest.is_empty());
    assert_eq!(filled.filled(), [1, 2, 30, 4, 5, 6]);
    // The readers keep the buffer.
    drop(rest);
    assert_eq!(filled.filled().len(), 6);
    let mut empty = Rest::<u16>::default();
    empty.publish(1);
    assert!(empty.shared().filled().is_empty());
}

#[test]
fn a_copy_is_a_buffer_of_its_own() {
    let mut rest = Rest::new(count(4), None);
    rest.publish(1);
    let mut copy = rest.clone();
    copy[0] = 7;
    assert_eq!((&*rest, &*copy), (&[2, 3, 4][..], &[7, 3, 4][..]));
    assert_ne!(rest, copy);
}

#[test]
fn a_buffer_goes_to_its_pool_with_the_last_that_uses_it() {
    let pool = Pool::default();
    let rest = Rest::new(count(5), Some(pool.clone()));
    let filled = rest.shared();
    drop(rest);
    assert_eq!(pool.take(5), [0; 5], "the readers have it");
    drop(filled);
    assert_eq!(pool.take(5), count(5));
}

#[test]
fn readers_see_whole_rows_while_one_thread_fills() {
    // Readers on other threads check that every row they see holds its own value.
    const ROW: usize = if cfg!(miri) { 16 } else { 4096 };
    const ROWS: usize = if cfg!(miri) { 12 } else { 256 };
    let mut rest = Rest::new(vec![0u8; ROW * ROWS], None);
    let filled = rest.shared();
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                loop {
                    let seen = filled.filled();
                    assert_eq!(seen.len() % ROW, 0);
                    for (r, row) in seen.chunks(ROW).enumerate() {
                        assert!(row.iter().all(|&b| usize::from(b) == r % 251 + 1));
                    }
                    if seen.len() == ROW * ROWS {
                        break;
                    }
                    std::thread::yield_now();
                }
            });
        }
        for r in 0..ROWS {
            // The row after is written before this one is final, as the filters do.
            let next = rest.len().min(2 * ROW);
            rest[ROW..next].fill(77);
            rest[..ROW].fill((r % 251 + 1) as u8);
            rest.publish(ROW);
        }
    });
}

#[test]
fn parts_of_a_buffer_are_written_apart_and_joined_in_order() {
    let mut first = Rest::new(vec![0u16; 9], None);
    let filled = first.shared();
    let mut second = first.split_off(3);
    let mut third = second.split_off(4);
    assert_eq!((first.len(), second.len(), third.len()), (3, 4, 2));
    third.fill(3);
    second.fill(2);
    // Only the part that holds the first numbers makes any final.
    second.publish(2);
    third.publish(1);
    assert!(filled.filled().is_empty());
    assert_eq!((second.len(), third.len()), (4, 2));
    first.fill(1);
    // A part takes the one after it, and no other.
    let third = first.join(third).unwrap_err();
    let other = Rest::new(vec![7u16; 2], None);
    assert_eq!(first.join(other).unwrap_err().len(), 2);
    first.join(second).unwrap();
    assert_eq!(*first, [1, 1, 1, 2, 2, 2, 2]);
    first.publish(5);
    assert_eq!(filled.filled(), [1, 1, 1, 2, 2]);
    first.join(third).unwrap();
    assert_eq!(*first, [2, 2, 3, 3]);
    first.publish(usize::MAX);
    assert_eq!(filled.filled(), [1, 1, 1, 2, 2, 2, 2, 3, 3]);
}

#[test]
fn a_part_with_no_number_leaves_the_count_to_the_one_after_it() {
    let mut none = Rest::new(vec![5u8; 4], None);
    let filled = none.shared();
    let mut all = none.split_off(0);
    assert!(none.is_empty());
    all.publish(1);
    none.publish(1);
    assert_eq!(filled.filled(), [5]);
    // What became final is no longer the next part's start.
    let mut all = none.join(all).unwrap_err();
    all.publish(usize::MAX);
    assert_eq!(filled.filled(), [5; 4]);
    // Past the end, nothing is kept and nothing given.
    let mut rest = Rest::new(vec![1u8; 2], None);
    assert!(rest.split_off(9).is_empty());
    assert_eq!(rest.len(), 2);
}

#[test]
fn threads_write_their_parts_at_once_while_readers_see_what_is_final() {
    const ROW: usize = if cfg!(miri) { 16 } else { 2048 };
    const PARTS: usize = if cfg!(miri) { 6 } else { 48 };
    let mut whole = Rest::new(vec![0u8; ROW * PARTS], None);
    let filled = whole.shared();
    let mut rest = whole.split_off(0);
    let mut parts = Vec::new();
    while !rest.is_empty() {
        let after = rest.split_off(ROW);
        parts.push(std::mem::replace(&mut rest, after));
    }
    let (back, painted) = mpsc::channel();
    // Three threads write a part each at a time, the later parts first.
    let parts = Mutex::new(parts.into_iter().enumerate().collect::<Vec<_>>());
    std::thread::scope(|scope| {
        scope.spawn(|| {
            loop {
                let seen = filled.filled();
                assert_eq!(seen.len() % ROW, 0);
                for (r, row) in seen.chunks(ROW).enumerate() {
                    assert!(row.iter().all(|&b| usize::from(b) == r + 1));
                }
                if seen.len() == ROW * PARTS {
                    break;
                }
                std::thread::yield_now();
            }
        });
        for _ in 0..3 {
            let (parts, back) = (&parts, back.clone());
            scope.spawn(move || {
                loop {
                    let Some((at, mut part)) = parts.lock().unwrap().pop() else {
                        break;
                    };
                    part.fill((at + 1) as u8);
                    back.send((at, part)).unwrap();
                }
            });
        }
        drop(back);
        // One takes them back in order, whenever they come.
        let mut waiting: Vec<Option<Rest<u8>>> = (0..PARTS).map(|_| None).collect();
        let mut next = 0;
        for (at, part) in painted {
            waiting[at] = Some(part);
            while let Some(part) = waiting.get_mut(next).and_then(Option::take) {
                whole.join(part).unwrap();
                whole.publish(ROW);
                next += 1;
            }
        }
        assert_eq!(next, PARTS);
    });
}

#[test]
fn threads_that_never_meet_make_their_parts_final_one_after_the_other() {
    // Only the count goes from the first thread to the second, and from it to the reader: Miri
    // finds a race if it doesn't carry the first one's numbers as well.
    for _ in 0..if cfg!(miri) { 16 } else { 200 } {
        let mut first = Rest::new(vec![0u16; 8], None);
        let (filled, mut second) = (first.shared(), first.split_off(4));
        let whole = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                first.fill(1);
                first.publish(4);
            });
            scope.spawn(|| {
                second.fill(2);
                while !second.is_empty() {
                    second.publish(4);
                    std::thread::yield_now();
                }
                whole.store(true, Ordering::Relaxed);
            });
            scope.spawn(|| {
                // The flag orders nothing: a look at the count before would.
                while !whole.load(Ordering::Relaxed) {
                    std::thread::yield_now();
                }
                let seen = filled.filled();
                assert!([1, 1, 1, 1, 2, 2, 2, 2].starts_with(seen));
            });
        });
    }
}
