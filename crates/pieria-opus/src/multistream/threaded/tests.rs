use super::*;

#[test]
fn streams_are_shared_by_their_work() {
    // 5.1: two stereo streams and two mono ones.
    assert_eq!(assign(4, 2, 4), [vec![0], vec![1], vec![2], vec![3]]);
    assert_eq!(assign(4, 2, 2), [vec![0, 2], vec![1, 3]]);
    assert_eq!(assign(4, 2, 3), [vec![0], vec![1], vec![2, 3]]);
    // 7.1: three stereo streams and two mono ones.
    assert_eq!(assign(5, 3, 2), [vec![0, 2], vec![1, 3, 4]]);
}
