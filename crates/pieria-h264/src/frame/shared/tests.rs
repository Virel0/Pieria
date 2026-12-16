use super::*;

#[test]
fn fills_from_the_top_and_gives_back_its_buffer() {
    let plane = Plane::new(vec![9; 10]);
    assert_eq!(plane.len(), 10);
    assert!(
        plane.filled().is_empty(),
        "what the buffer held is never read"
    );
    assert_eq!(plane.append(&[1, 2, 3, 4]), 4);
    assert_eq!(plane.append(&[5, 6]), 2);
    assert_eq!(plane.filled(), [1, 2, 3, 4, 5, 6]);
    // Past the end, as much as fits.
    assert_eq!(plane.append(&[7, 8, 9, 10, 11]), 4);
    assert_eq!(plane.append(&[12]), 0);
    assert_eq!(plane.filled(), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    assert_eq!(plane.into_vec(), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    let empty = Plane::new(Vec::new());
    assert_eq!(empty.append(&[1]), 0);
    assert!(empty.filled().is_empty());
}

#[test]
fn readers_see_whole_rows_while_one_thread_fills() {
    // One thread appends rows of a value each; readers on other threads check that every
    // filled row they see holds its own value, never part of the next.
    const ROW: usize = 4096;
    const ROWS: usize = 256;
    let plane = Plane::new(vec![0; ROW * ROWS]);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                loop {
                    let seen = plane.filled();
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
            let value = u8::try_from(r % 251 + 1).unwrap();
            assert_eq!(plane.append(&[value; ROW]), ROW);
        }
    });
}
