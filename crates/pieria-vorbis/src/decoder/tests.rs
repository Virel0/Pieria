use super::*;

#[test]
fn splits_xiph_laced_headers() {
    let mut data = vec![2, 255, 45, 7];
    data.extend(std::iter::repeat_n(1u8, 300));
    data.extend([2; 7]);
    data.extend([3; 11]);
    let [a, b, c] = split_xiph(&data).unwrap();
    assert_eq!((a.len(), b.len(), c.len()), (300, 7, 11));
    assert!(a.iter().all(|&x| x == 1) && b.iter().all(|&x| x == 2));
    for bad in [&[][..], &[1, 3, 3, 0, 0, 0], &[2, 255], &[2, 10, 10, 0]] {
        assert!(split_xiph(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_long_window_next_to_short_blocks_slopes_over_the_short_size() {
    // Vorbis I, 4.3.1: a 2048 block with short blocks on both sides of 256.
    let s = Shape::new(2048, 256, true, true);
    assert_eq!(
        (s.left, s.left_len, s.right, s.right_len),
        (448, 128, 1472, 128)
    );
    let s = Shape::new(2048, 256, false, false);
    assert_eq!(
        (s.left, s.left_len, s.right, s.right_len),
        (0, 1024, 1024, 1024)
    );
    let s = Shape::new(256, 256, false, false);
    assert_eq!(
        (s.left, s.left_len, s.right, s.right_len),
        (0, 128, 128, 128)
    );
}
