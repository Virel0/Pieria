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
