use super::*;

/// A plane whose byte `i` is `i`, so a row says where it was read from.
fn plane(len: usize) -> Vec<u8> {
    (0..len).map(|i| i as u8).collect()
}

#[test]
fn a_window_is_made_only_where_every_row_fits() {
    let mut p = plane(100);
    let mut made = |first, stride, rows| Window::<_, 8>::new(&mut p, first, stride, rows).is_some();
    // Rows 0 to 3 of 8 bytes, 20 apart, from 32: the last ends at 100.
    assert!(made(32, 20, 4));
    assert!(!made(33, 20, 4));
    assert!(!made(32, 20, 5));
    assert!(made(68, 8, 4));
    assert!(!made(69, 8, 4));
    // Rows that would share bytes, and none at all.
    assert!(!made(0, 7, 4));
    assert!(!made(0, 0, 4));
    assert!(!made(0, 20, 0));
    // Sums past a `usize`, as from a place before the plane's first sample.
    assert!(!made(usize::MAX, 8, 4));
    assert!(!made(usize::MAX - 31, 8, 4));
    assert!(!made(0, usize::MAX, 4));
    assert!(!made(1, usize::MAX / 3, 4));
    assert!(!made(0, 8, usize::MAX));
    assert!(Window::<&mut [u8], 8>::new(&mut [], 0, 8, 1).is_none());
    assert!(Window::<_, 8>::over(&p, 32, 20, 4).is_some());
    assert!(Window::<_, 8>::over(&p, 33, 20, 4).is_none());
}

#[test]
fn every_window_of_a_small_plane_reads_and_writes_within_it() {
    // Every start and stride of a plane of 40 bytes, with a guard each side that no write may
    // touch: what the window allows is what indexing the slice allows.
    for first in 0..44 {
        for stride in 0..14 {
            let mut all = plane(56);
            let fits = stride >= 6 && first + 3 * stride + 6 <= 40;
            let Some(mut w) = Window::<_, 6>::new(&mut all[8..48], first, stride, 4) else {
                assert!(!fits, "{first} {stride}");
                continue;
            };
            assert!(fits, "{first} {stride}");
            let mut want = plane(56);
            for i in 0..4 {
                let at = 8 + first + i * stride;
                assert_eq!(w.row(i), want[at..at + 6], "{first} {stride}");
                assert_eq!(w.part::<3>(i, 3), want[at + 3..at + 6], "{first} {stride}");
                w.put(i, 2, [200 + i as u8; 4]);
                want[at + 2..at + 6].fill(200 + i as u8);
            }
            // Past the row's end, or no such row: nothing is written, and zeros read.
            w.put(1, 3, [9; 4]);
            w.put(1, usize::MAX, [9; 2]);
            w.put(4, 0, [9; 6]);
            assert_eq!(w.row(4), [0; 6]);
            assert_eq!(w.part::<4>(1, 3), [0; 4]);
            assert_eq!(w.part::<2>(1, usize::MAX), [0; 2]);
            assert_eq!(all, want, "{first} {stride}");
        }
    }
}

#[test]
fn every_band_of_a_small_plane_reads_and_writes_within_it() {
    for first in 0..44 {
        for stride in 0..9 {
            let mut all = plane(56);
            let fits = stride >= 5 && first + 7 * stride + 5 <= 40;
            let Some(mut band) = Band::new(&mut all[8..48], first, stride, 5) else {
                assert!(!fits, "{first} {stride}");
                continue;
            };
            assert!(fits, "{first} {stride}");
            let mut want = plane(56);
            for i in 0..8 {
                let at = 8 + first + i * stride;
                assert_eq!(band.part::<5>(i, 0), want[at..at + 5], "{first} {stride}");
                band.put(i, 3, [200 + i as u8; 2]);
                want[at + 3..at + 5].fill(200 + i as u8);
            }
            // Past the row's end, or no such row: nothing is written, and zeros read.
            band.put(1, 4, [9; 2]);
            band.put(1, usize::MAX, [9; 2]);
            band.put(8, 0, [9; 5]);
            assert_eq!(band.part::<2>(1, 4), [0; 2]);
            assert_eq!(band.part::<2>(1, usize::MAX), [0; 2]);
            assert_eq!(band.part::<5>(8, 0), [0; 5]);
            assert_eq!(all, want, "{first} {stride}");
        }
    }
    // Sums past a `usize`.
    let mut p = plane(100);
    assert!(Band::new(&mut p, usize::MAX, 8, 8).is_none());
    assert!(Band::new(&mut p, 0, usize::MAX, 8).is_none());
    assert!(Band::new(&mut p, 1, usize::MAX / 7, 8).is_none());
    assert!(Band::new(&mut p, 0, usize::MAX / 8, usize::MAX / 8).is_none());
}
