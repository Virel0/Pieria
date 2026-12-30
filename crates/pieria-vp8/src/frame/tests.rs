use super::*;

#[test]
fn rows_are_there_once_they_are_final_and_buffers_come_back() {
    let pool = Pool::default();
    let size = Size::new(33, 47);
    assert_eq!((size.mbs, size.count()), ([3, 3], 9));
    let (frame, mut rest) = Frame::new(size, false, &Limits::default(), &pool).unwrap();
    for plane in &mut rest {
        plane.fill(7);
    }
    assert!(frame.view(0).data.is_empty());
    // One row but for the lines its lower neighbour's filter changes.
    frame.hand_on(&mut rest, 1);
    frame.wait(8);
    assert_eq!(frame.planes[0].done().len(), 12 * 48);
    assert_eq!(frame.planes[2].done().len(), 4 * 24);
    assert!(!frame.finished());
    // The others by the end of the work, whatever stopped it, as zeros.
    frame.finish(&mut rest);
    frame.wait(usize::MAX);
    assert!(frame.finished());
    let view = frame.view(1);
    assert_eq!((view.data.len(), view.height), (24 * 24, 24));
    assert_eq!((view.data[4 * 24 - 1], view.data[4 * 24]), (7, 0));
    drop(rest);
    drop(frame);
    assert_eq!(pool.lock().unwrap().len(), 1);
    let _again = Frame::new(size, false, &Limits::default(), &pool).unwrap();
    assert!(pool.lock().unwrap().is_empty());
}

#[test]
fn a_frame_past_the_limits_is_refused() {
    let limits = Limits {
        max_allocation: 9 * 384 - 1,
        ..Limits::default()
    };
    let size = Size::new(48, 48);
    let refused = Frame::new(size, false, &limits, &Pool::default());
    assert!(matches!(refused, Err(Error::TooLarge { .. })));
}
