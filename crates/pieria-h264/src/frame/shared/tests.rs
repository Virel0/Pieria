use super::*;

#[test]
fn fills_from_the_top_and_gives_back_its_buffer() {
    let plane = Plane::new(vec![9; 10]);
    let source: Vec<u8> = (1..=12).collect();
    assert!(
        plane.filled().is_empty(),
        "what the buffer held is never read"
    );
    assert_eq!(plane.fill_from(&source, 4), 4);
    assert_eq!(plane.fill_from(&source, 6), 2);
    assert_eq!(plane.fill_from(&source, 3), 0, "filled bytes stay");
    assert_eq!(plane.filled(), [1, 2, 3, 4, 5, 6]);
    // Past the end, as much as fits.
    assert_eq!(plane.fill_from(&source, 12), 4);
    assert_eq!(plane.fill_from(&source, 12), 0);
    assert_eq!(plane.filled(), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    assert_eq!(plane.into_vec(), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    let empty = Plane::new(Vec::new());
    assert_eq!(empty.fill_from(&source, 1), 0);
    assert!(empty.filled().is_empty());
    // A source shorter than asked for gives what it has.
    let short = Plane::new(vec![0; 4]);
    assert_eq!(short.fill_from(&[7, 8], 4), 2);
    assert_eq!(short.filled(), [7, 8]);
    // Its own filled part as the source copies nothing.
    let own = short.filled();
    assert_eq!(short.fill_from(own, 4), 0);
}

#[test]
fn two_fillers_put_every_byte_in_its_place() {
    // Two threads fill one plane from the same source, a row at a time and racing each other:
    // each byte lands where the source has it, never after what the other filled.
    const ROW: usize = 1024;
    const ROWS: usize = 128;
    let source: Vec<u8> = (0..ROW * ROWS).map(|i| (i / ROW % 251) as u8).collect();
    let plane = Plane::new(vec![0; ROW * ROWS]);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                for r in 1..=ROWS {
                    plane.fill_from(&source, r * ROW);
                }
            });
        }
    });
    assert_eq!(plane.filled(), &source[..]);
}

#[test]
fn readers_see_whole_rows_while_one_thread_fills() {
    // One thread fills rows of a value each; readers on other threads check that every filled
    // row they see holds its own value, never part of the next.
    const ROW: usize = 4096;
    const ROWS: usize = 256;
    let source: Vec<u8> = (0..ROW * ROWS).map(|i| (i / ROW % 251 + 1) as u8).collect();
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
        for r in 1..=ROWS {
            assert_eq!(plane.fill_from(&source, r * ROW), ROW);
        }
    });
}
