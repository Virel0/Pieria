use super::*;

#[test]
fn reuses_a_large_buffer_handed_back_zeroed_to_the_length_asked() {
    let mut first = take(100_000);
    assert_eq!(first.len(), 100_000);
    first.fill(7);
    let at = first.as_ptr();
    give(first);
    let second = take(90_000);
    assert_eq!(second.as_ptr(), at, "the same memory");
    assert_eq!(second.len(), 90_000);
    assert!(second.iter().all(|&b| b == 0));
    // A larger one than any kept is new.
    give(second);
    let third = take(200_000);
    assert_ne!(third.as_ptr(), at);
    assert_eq!(third.len(), 200_000);
}

#[test]
fn keeps_neither_small_buffers_nor_too_many() {
    give(vec![1; 10]);
    assert!(take(10).iter().all(|&b| b == 0));
    for _ in 0..(MAX_KEPT + 5) {
        give(vec![0; KEEP_FROM]);
    }
    KEPT.with(|kept| assert!(kept.borrow().len() <= MAX_KEPT));
}
