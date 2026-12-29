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
    assert!(Window::<8, 4>::new(&mut p, 68, 8).is_some());
    assert!(Window::<8, 4>::new(&mut p, 69, 8).is_none());
    assert!(Window::<8, 4>::new(&mut [], 0, 8).is_none());
    // Rows that would share bytes.
    assert!(Window::<8, 4>::new(&mut p, 0, 7).is_none());
    assert!(Window::<8, 4>::new(&mut p, 0, 0).is_none());
    // Sums past a `usize`, as from a place before the plane's first sample.
    assert!(Window::<8, 4>::new(&mut p, usize::MAX, 8).is_none());
    assert!(Window::<8, 4>::new(&mut p, usize::MAX - 31, 8).is_none());
    assert!(Window::<8, 4>::new(&mut p, 0, usize::MAX).is_none());
    assert!(Window::<8, 4>::new(&mut p, 1, usize::MAX / 3).is_none());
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
            let mut want = plane(56);
            for i in 0..4 {
                let at = 8 + first + i * stride;
                assert_eq!(w.row(i), want[at..at + 6], "{first} {stride}");
                w.put(i, 2, [200 + i as u8; 4]);
                want[at + 2..at + 6].fill(200 + i as u8);
            }
            // Past the row's end, or no such row: nothing is written, and zeros read.
            w.put(1, 3, [9; 4]);
            w.put(1, usize::MAX, [9; 2]);
            w.put(4, 0, [9; 6]);
            assert_eq!(w.row(4), [0; 6]);
            assert_eq!(all, want, "{first} {stride}");
        }
    }
}

#[test]
fn a_window_of_wider_samples_counts_in_samples() {
    let mut p: Vec<u16> = (0..100).map(|i| 1000 + i).collect();
    assert!(Window::<8, 4, u16>::over(&mut p, 33, 20).is_none());
    let mut w = Window::<8, 4, u16>::over(&mut p, 32, 20).unwrap();
    assert_eq!(w.row(3), [1092, 1093, 1094, 1095, 1096, 1097, 1098, 1099]);
    assert_eq!(w.row(4), [0; 8]);
    w.put(1, 6, [7, 8]);
    w.put(1, 7, [9, 9]);
    assert_eq!(p[57..61], [1057, 7, 8, 1060]);
}
