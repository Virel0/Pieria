use super::*;

/// A plane whose byte `i` is `i`, so a row says where it was read from.
fn plane(len: usize) -> Vec<u8> {
    (0..len).map(|i| i as u8).collect()
}

#[test]
fn a_window_is_made_only_where_every_row_fits() {
    let mut p = plane(100);
    // Rows 0 to 3 of 8 bytes, 20 apart, from 32: the last ends at 100.
    assert!(Window::<8, 4>::new(&mut p, 32, 20).is_some());
    assert!(Window::<8, 4>::new(&mut p, 33, 20).is_none());
    assert!(Window::<8, 4>::new(&mut p, 12, 27).is_none());
    assert!(Window::<8, 4>::new(&mut p, 68, 8).is_some());
    assert!(Window::<8, 4>::new(&mut p, 69, 8).is_none());
    assert!(Window::<8, 4>::new(&mut p[..31], 0, 8).is_none());
    assert!(Window::<8, 4>::new(&mut [], 0, 8).is_none());
    // Rows that would share bytes.
    assert!(Window::<8, 4>::new(&mut p, 0, 7).is_none());
    assert!(Window::<8, 4>::new(&mut p, 0, 0).is_none());
    assert!(Window::<8, 1>::new(&mut p, 0, 7).is_none());
    // Sums past a `usize`.
    assert!(Window::<8, 4>::new(&mut p, usize::MAX, 8).is_none());
    assert!(Window::<8, 4>::new(&mut p, usize::MAX - 31, 8).is_none());
    assert!(Window::<8, 4>::new(&mut p, 0, usize::MAX).is_none());
    assert!(Window::<8, 4>::new(&mut p, 1, usize::MAX / 3).is_none());
    // A window of one row doesn't use the stride.
    assert!(Window::<4, 1>::new(&mut p, 96, usize::MAX).is_some());
    assert!(Window::<4, 1>::new(&mut p, 97, usize::MAX).is_none());
}

#[test]
fn rows_are_read_where_they_lie() {
    let mut p = plane(100);
    let w = Window::<8, 4>::new(&mut p, 32, 20).unwrap();
    assert_eq!(w.row(0), [32, 33, 34, 35, 36, 37, 38, 39]);
    assert_eq!(w.row(1), [52, 53, 54, 55, 56, 57, 58, 59]);
    assert_eq!(w.row(3), [92, 93, 94, 95, 96, 97, 98, 99]);
    // No such row.
    assert_eq!(w.row(4), [0; 8]);
    assert_eq!(w.row(usize::MAX), [0; 8]);
    let w = Window::<4, 16>::new(&mut p, 0, 4).unwrap();
    assert_eq!(w.row(15), [60, 61, 62, 63]);
}

#[test]
fn writes_change_their_bytes_and_no_others() {
    let mut p = plane(100);
    let mut w = Window::<8, 4>::new(&mut p, 32, 20).unwrap();
    w.put(0, 0, [200; 8]);
    w.put(3, 0, [201; 8]);
    w.put(1, 3, [202, 203]);
    w.put(2, 7, [204]);
    assert_eq!(w.row(1), [52, 53, 54, 202, 203, 57, 58, 59]);
    // Past the row's end, or no such row: nothing is written.
    w.put(1, 7, [9, 9]);
    w.put(1, 8, [9]);
    w.put(1, usize::MAX, [9, 9]);
    w.put(4, 0, [9; 8]);
    w.put(usize::MAX, 0, [9]);
    w.put(0, 0, [9; 9]);
    let mut want = plane(100);
    want[32..40].fill(200);
    want[92..100].fill(201);
    want[55] = 202;
    want[56] = 203;
    want[79] = 204;
    assert_eq!(p, want);
}

#[test]
fn every_window_of_a_small_plane_reads_and_writes_within_it() {
    // Every start and stride of a plane of 40 bytes, with a guard each side that no write may
    // touch: what the window allows is what indexing the slice allows.
    for first in 0..44 {
        for stride in 0..14 {
            let mut all = plane(56);
            let fits = stride >= 6 && first + 3 * stride + 6 <= 40;
            let Some(mut w) = Window::<6, 4>::new(&mut all[8..48], first, stride) else {
                assert!(!fits, "{first} {stride}");
                continue;
            };
            assert!(fits, "{first} {stride}");
            for i in 0..4 {
                let at = 8 + first + i * stride;
                assert_eq!(w.row(i)[0], at as u8);
                assert_eq!(w.row(i)[5], (at + 5) as u8);
                w.put(i, 1, [255; 4]);
            }
            let mut want = plane(56);
            for i in 0..4 {
                let at = 8 + first + i * stride;
                want[at + 1..at + 5].fill(255);
            }
            assert_eq!(all, want, "{first} {stride}");
        }
    }
}

#[test]
fn a_window_over_a_plane_only_read_gives_the_same_rows() {
    let mut p = plane(100);
    let shared = p.clone();
    // Made where every row fits, by the same rules as one to write through.
    for (first, stride) in [
        (32, 20),
        (33, 20),
        (12, 27),
        (68, 8),
        (69, 8),
        (0, 7),
        (0, 0),
    ] {
        let read = Window::<8, 4, &[u8]>::over(&shared, first, stride);
        let written = Window::<8, 4>::new(&mut p, first, stride);
        assert_eq!(read.is_some(), written.is_some(), "{first}, {stride}");
        if let (Some(read), Some(written)) = (read, written) {
            for i in 0..5 {
                assert_eq!(read.row(i), written.row(i), "row {i} from {first}");
            }
        }
    }
    assert!(Window::<8, 4, &[u8]>::over(&shared, usize::MAX, 8).is_none());
    assert!(Window::<8, 4, &[u8]>::over(&shared, 0, usize::MAX).is_none());
    assert!(Window::<8, 4, &[u8]>::over(&[], 0, 8).is_none());
    let w = Window::<4, 16, &[u8]>::over(&shared, 0, 4).unwrap();
    assert_eq!(w.row(15), [60, 61, 62, 63]);
    assert_eq!(w.row(16), [0; 4]);
}

#[test]
fn parts_of_rows_are_read_where_they_lie() {
    let p = plane(100);
    let w = Window::<8, 4, &[u8]>::over(&p, 32, 20).unwrap();
    assert_eq!(w.part::<8>(0, 0), w.row(0));
    assert_eq!(w.part::<3>(1, 2), [54, 55, 56]);
    assert_eq!(w.part::<1>(3, 7), [99]);
    assert_eq!(w.part::<0>(3, 8), []);
    // Past the row's end, or no such row: zeros.
    assert_eq!(w.part::<2>(1, 7), [0; 2]);
    assert_eq!(w.part::<9>(0, 0), [0; 9]);
    assert_eq!(w.part::<1>(1, 8), [0]);
    assert_eq!(w.part::<1>(1, usize::MAX), [0]);
    assert_eq!(w.part::<4>(4, 0), [0; 4]);
    assert_eq!(w.part::<4>(usize::MAX, 0), [0; 4]);
    // Through a window made to write, the same.
    let mut q = plane(100);
    let w = Window::<8, 4>::new(&mut q, 32, 20).unwrap();
    assert_eq!(w.part::<3>(1, 2), [54, 55, 56]);
    assert_eq!(w.part::<2>(1, 7), [0; 2]);
}

#[test]
fn every_part_of_every_window_of_a_small_plane_lies_within_it() {
    // Every start and stride of a plane of 40 bytes with a guard each side that no read may
    // reach, and every part of each row: what is read is the plane's own bytes.
    let all = plane(56);
    for first in 0..44 {
        for stride in 0..14 {
            let Some(w) = Window::<6, 4, &[u8]>::over(&all[8..48], first, stride) else {
                continue;
            };
            for i in 0..5 {
                for at in 0..8 {
                    let got = w.part::<3>(i, at);
                    let start = 8 + first + i * stride + at;
                    let want = if i < 4 && at + 3 <= 6 {
                        [start as u8, (start + 1) as u8, (start + 2) as u8]
                    } else {
                        [0; 3]
                    };
                    assert_eq!(got, want, "{first} {stride} row {i} from {at}");
                    assert!(got.iter().all(|&b| b == 0 || (8..48).contains(&b)));
                }
            }
        }
    }
}
