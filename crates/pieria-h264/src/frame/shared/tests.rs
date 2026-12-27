use super::*;

#[test]
fn hands_on_from_the_top_and_gives_back_its_buffer() {
    let (plane, mut rest) = split(vec![9u8; 10]);
    assert!(
        plane.done().is_empty(),
        "what the buffer held is never read"
    );
    assert_eq!(rest.len(), 10);
    rest[..4].copy_from_slice(&[1, 2, 3, 4]);
    rest.hand_on(4);
    assert_eq!(plane.done(), [1, 2, 3, 4]);
    // What is left starts after them, whatever the buffer held there.
    assert_eq!(*rest, [9; 6]);
    rest[0] = 5;
    assert_eq!(plane.done(), [1, 2, 3, 4], "written, but not handed on");
    rest.hand_on(0);
    assert_eq!((plane.done().len(), rest.len()), (4, 6));
    rest.hand_on(1);
    assert_eq!(plane.done(), [1, 2, 3, 4, 5]);
    // Past the end, as much as there is.
    rest.hand_on(12);
    assert_eq!(plane.done(), [1, 2, 3, 4, 5, 9, 9, 9, 9, 9]);
    assert!(rest.is_empty());
    drop(rest);
    assert_eq!(plane.into_vec().unwrap(), [1, 2, 3, 4, 5, 9, 9, 9, 9, 9]);
}

#[test]
fn a_buffer_comes_back_only_once_its_thread_has_let_go() {
    let (plane, rest) = split(vec![1u8; 4]);
    assert_eq!(plane.into_vec(), None);
    // This end keeps it alive alone.
    assert_eq!(*rest, [1; 4]);
    let (plane, rest) = split(vec![1u8; 4]);
    drop(rest);
    assert_eq!(plane.into_vec().unwrap().len(), 4);
}

#[test]
fn a_plane_of_no_samples_holds_none() {
    let mut none = Rest::<u8>::default();
    none.hand_on(0);
    assert!(none.is_empty() && none.first_mut().is_none());
    let (plane, mut rest) = split(Vec::<u8>::new());
    rest.hand_on(0);
    assert!(rest.is_empty() && plane.done().is_empty());
    drop(rest);
    assert!(plane.into_vec().unwrap().is_empty());
}

/// One thread decodes rows of a value each in place, going back over the row before as the
/// deblocking filter does, and hands each on two rows later; readers on other threads check that
/// every row they see holds its last value, never one from before.
fn readers_see_finished_rows<S: Copy + PartialEq + Send + Sync + std::fmt::Debug>(
    (row, rows): (usize, usize),
    of: impl Fn(usize) -> S + Sync,
) {
    let (plane, mut rest) = split(vec![of(0); row * rows]);
    let (plane, of) = (&plane, &of);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(move || {
                loop {
                    let seen = plane.done();
                    assert_eq!(seen.len() % row, 0);
                    for (r, line) in seen.chunks(row).enumerate() {
                        assert!(line.iter().all(|&s| s == of(r % 250 + 1)), "row {r}");
                    }
                    if seen.len() == row * rows {
                        break;
                    }
                    std::thread::yield_now();
                }
            });
        }
        for r in 0..=rows {
            // The rows held are the one before `r` and those from it on.
            let first = r.saturating_sub(1);
            assert_eq!(rest.len(), row * (rows - first));
            if r < rows {
                let at = (r - first) * row;
                rest[at..at + row].fill(of(251));
            }
            if r > 0 {
                rest[..row].fill(of((r - 1) % 250 + 1));
            }
            rest.hand_on(if r > 0 { row } else { 0 });
        }
    });
    drop(rest);
}

#[test]
fn readers_see_whole_rows_while_one_thread_decodes() {
    let size = if cfg!(miri) { (32, 12) } else { (4096, 256) };
    readers_see_finished_rows(size, |v| v as u8);
}

#[test]
fn a_plane_of_two_byte_samples_counts_in_samples() {
    let size = if cfg!(miri) { (16, 12) } else { (1000, 256) };
    readers_see_finished_rows(size, |v| (v * 4) as u16);
}
