use super::*;
use crate::frame::shared::Plane;

/// Every length to past two registers, and one of many, from each place a register's start may
/// be off by: the copy is the twin's, and what lies around it stays.
#[test]
fn copies_match_their_twin_at_every_offset() {
    for len in (0..40).chain([1000]) {
        let from: Vec<u8> = (0..len).map(|i| (i * 7 + 1) as u8).collect();
        let wide: Vec<Deep<10>> = (0..len).map(|i| Deep((i * 5 % 1024) as u16)).collect();
        for skip in 0..16 {
            let (mut a, mut b) = (vec![0xA5; skip + len + 3], vec![0xA5; skip + len + 3]);
            stream(&from, &mut a[skip..skip + len]);
            stream_twin(&from, &mut b[skip..skip + len]);
            assert_eq!(a, b, "{len} bytes from {skip}");
            assert_eq!(a[skip..skip + len], from);
            let old = vec![Deep(77); skip + len + 3];
            let (mut a, mut b) = (old.clone(), old);
            deep(&wide, &mut a[skip..skip + len]);
            stream_twin(&wide, &mut b[skip..skip + len]);
            assert_eq!(a, b, "{len} samples from {skip}");
        }
    }
}

#[test]
fn slices_of_two_lengths_are_left_alone() {
    let mut to = [9u8; 20];
    stream(&[1; 32], &mut to);
    stream(&[1; 16], &mut to);
    assert_eq!(to, [9; 20]);
    let mut to = [Deep::<10>(9); 20];
    deep(&[Deep(1); 32], &mut to);
    assert_eq!(to, [Deep(9); 20]);
}

/// Rows streamed into a shared plane by one thread are whole wherever another sees them.
#[test]
fn readers_see_whole_rows_streamed_by_another_thread() {
    let (row, rows) = if cfg!(miri) { (64, 6) } else { (4096, 256) };
    let source: Vec<u8> = (0..row * rows).map(|i| (i / row % 251 + 1) as u8).collect();
    let plane = Plane::new(vec![0; row * rows]);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                loop {
                    let seen = plane.filled();
                    assert_eq!(seen, &source[..seen.len()]);
                    if seen.len() == row * rows {
                        break;
                    }
                    std::thread::yield_now();
                }
            });
        }
        for r in 1..=rows {
            assert_eq!(plane.fill_with(&source, 0, r * row, stream), row);
        }
    });
}
