use pieria_core::Limits;

use super::*;

/// How many rows of each plane of `shared` are final.
fn rows_final(shared: &Shared<u8>) -> [usize; 3] {
    shared.planes.each_ref().map(|plane| plane.from(0, 0).1)
}

#[test]
fn rows_are_handed_on_once_no_filter_can_change_them() {
    let pool = Pool::default();
    let shared = Shared::<u8>::new([100, 150], [1, 1], 8, (&Limits::default(), &pool)).unwrap();
    assert_eq!((shared.bands(), rows_final(&shared)), (3, [0; 3]));
    let mut cur = Picture::over(&shared);
    // A second taker gets nothing to write.
    assert!(
        Picture::over(&shared)
            .planes
            .iter()
            .all(|p| p.data.is_empty())
    );
    cur.planes[0].rest_mut(0, 0).fill(7);
    cur.advance(&shared, 0, false);
    // All but the rows the next row's filter may change.
    assert_eq!(rows_final(&shared), [64 - LEAD, 32 - LEAD, 32 - LEAD]);
    assert!(shared.planes[0].row(0, 55, 128).iter().all(|&s| s == 7));
    assert!(shared.planes[0].row(0, 56, 128).is_empty());
    // The rows left are still the thread's own, and where they were.
    assert_eq!(cur.planes[0].row(0, 55, 1), []);
    assert_eq!(cur.planes[0].row(5, 56, 3), [7; 3]);
    shared.wait(55, 64);
    shared.wait(23, 32);
    cur.advance(&shared, 1, false);
    assert_eq!(rows_final(&shared), [128 - LEAD, 64 - LEAD, 64 - LEAD]);
    assert!(!shared.is_done());
    cur.advance(&shared, 2, true);
    assert_eq!(rows_final(&shared), [192, 96, 96]);
    shared.wait(usize::MAX, 1);
    assert!(shared.is_done());
}

#[test]
fn a_frame_that_stops_short_ends_in_zeros_and_its_planes_are_used_again() {
    let pool = Pool::default();
    let limits = Limits::default();
    let shared = Shared::<u8>::new([64, 128], [1, 1], 8, (&limits, &pool)).unwrap();
    let mut cur = Picture::over(&shared);
    cur.planes[0].rest_mut(0, 0).fill(9);
    cur.advance(&shared, 0, false);
    cur.finish(&shared);
    assert!(shared.is_done());
    let luma = shared.planes[0].from(0, 0).0;
    assert!(luma.iter().take(56 * 64).all(|&s| s == 9));
    assert!(luma.iter().skip(56 * 64).all(|&s| s == 0));
    // Not given back while the thread's end lives; then all three are.
    drop(shared);
    assert!(pool.0.lock().unwrap().is_empty());
    let shared = Shared::<u8>::new([64, 128], [1, 1], 8, (&limits, &pool)).unwrap();
    drop(cur);
    drop(shared);
    assert_eq!(pool.0.lock().unwrap().len(), 3);
    // A frame of the same size takes them, whatever they hold.
    let again = Shared::<u8>::new([64, 128], [1, 1], 8, (&limits, &pool)).unwrap();
    assert!(pool.0.lock().unwrap().is_empty());
    assert_eq!(rows_final(&again), [0; 3]);
}
