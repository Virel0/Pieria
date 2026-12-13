use super::*;

#[test]
fn a_smaller_picture_empties_the_spare_buffers_of_larger_ones() {
    let limits = Limits::default();
    let pool = Pool::default();
    let big = Current::new(8, 8, &limits).unwrap();
    let frame = Frame::new(8, 8, &limits, Some(pool.clone())).unwrap();
    frame.publish(&big, 0..8);
    drop(frame);
    assert_eq!(pool.lock().unwrap().rows.len(), 8);
    // A picture of the same size takes them; one of another size lets them go.
    let _same = Frame::new(8, 8, &limits, Some(pool.clone())).unwrap();
    assert_eq!(pool.lock().unwrap().rows.len(), 8);
    let small = Frame::new(2, 2, &limits, Some(pool.clone())).unwrap();
    assert!(pool.lock().unwrap().rows.is_empty());
    // A larger picture dropped after the size changed doesn't fill the pool again.
    drop(_same);
    assert!(pool.lock().unwrap().rows.is_empty());
    drop(small);
}
