use super::*;

/// Fills `f` up to `to` with each number's own place plus one.
fn count_up(f: &Filled<u16>, to: usize) {
    f.fill(to, |from, room| {
        for (i, v) in room.iter_mut().enumerate() {
            *v = (from + i + 1) as u16;
        }
    });
}

#[test]
fn fills_from_the_first_and_gives_back_its_buffer() {
    let f = Filled::new(vec![9u16; 6]);
    assert!(f.filled().is_empty(), "what the buffer held isn't read");
    count_up(&f, 2);
    assert_eq!(f.filled(), [1, 2]);
    f.fill(2, |_, _| panic!("filled numbers stay"));
    f.fill(1, |_, _| panic!("filled numbers stay"));
    f.fill(4, |from, room| assert_eq!((from, room.len()), (2, 2)));
    // Past the end, as many as fit.
    count_up(&f, 100);
    assert_eq!(f.filled(), [1, 2, 9, 9, 5, 6]);
    assert_eq!(f.into_vec(), [1, 2, 9, 9, 5, 6]);
    let empty = Filled::new(Vec::<u16>::new());
    count_up(&empty, 1);
    assert!(empty.filled().is_empty());
}

#[test]
fn an_aligned_one_leaves_out_what_it_needs_to() {
    let spare = spare_for_line::<u16>();
    let f = Filled::aligned(vec![9u16; 6 + spare]);
    count_up(&f, 100);
    assert_eq!(f.filled(), [1, 2, 3, 4, 5, 6]);
    if !cfg!(miri) {
        assert_eq!(f.filled().as_ptr().align_offset(CACHE_LINE), 0);
    }
    // The buffer comes back whole, the numbers somewhere in it.
    let buffer = f.into_vec();
    assert_eq!(buffer.len(), 6 + spare);
    assert!(buffer.windows(6).any(|w| w == [1, 2, 3, 4, 5, 6]));
    let short = Filled::aligned(vec![0u16; 3]);
    count_up(&short, 1);
    assert!(short.filled().is_empty());
    assert_eq!(short.into_vec(), [0; 3]);
}

#[test]
fn a_writer_may_read_what_is_filled() {
    let f = Filled::new(vec![0u16; 4]);
    count_up(&f, 2);
    let before = f.filled();
    f.fill(4, |_, room| room.copy_from_slice(f.filled()));
    assert_eq!((before, f.filled()), (&[1, 2][..], &[1, 2, 1, 2][..]));
}

#[test]
fn a_writer_that_panics_leaves_its_numbers_unfilled() {
    let f = Filled::new(vec![0u16; 4]);
    count_up(&f, 1);
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        f.fill(3, |_, room| {
            room[0] = 7;
            panic!("a writer stopping, for a test");
        });
    }));
    assert!(stopped.is_err());
    assert_eq!(f.filled(), [1]);
    count_up(&f, 4);
    assert_eq!(f.filled(), [1, 2, 3, 4]);
}

#[test]
fn readers_see_whole_rows_while_one_thread_fills() {
    // Readers on other threads check that every filled row they see holds its own value.
    const ROW: usize = if cfg!(miri) { 16 } else { 4096 };
    const ROWS: usize = if cfg!(miri) { 12 } else { 256 };
    let f = Filled::new(vec![0u8; ROW * ROWS]);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                loop {
                    let seen = f.filled();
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
            f.fill((r + 1) * ROW, |_, room| room.fill((r % 251 + 1) as u8));
        }
    });
}

#[test]
fn two_fillers_put_every_number_in_its_place() {
    const EACH: usize = 16;
    const TIMES: usize = if cfg!(miri) { 8 } else { 512 };
    let f = Filled::new(vec![0u16; EACH * TIMES]);
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                start.wait();
                for r in 1..=TIMES {
                    count_up(&f, r * EACH);
                    std::thread::yield_now();
                }
            });
        }
    });
    let right = (1..).zip(f.filled()).all(|(i, &v)| v == i);
    assert!(right && f.filled().len() == EACH * TIMES);
}
