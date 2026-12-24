use super::*;

#[test]
fn a_vector_is_scaled_by_the_ratio_of_the_frame_distances() {
    // Over 2 frames of 4: half.
    assert_eq!(mv_projection([64, -32], 2, 4), [32, -16]);
    // Backwards.
    assert_eq!(mv_projection([64, -32], -4, 4), [-64, 32]);
    // The table's reciprocal of 3 is a little short: 5461 / 16384.
    assert_eq!(mv_projection([300, 0], 1, 3), [100, 0]);
    // Distances past 31 are held there, and the result to 14 bits.
    assert_eq!(mv_projection([16000, 0], 100, 1), [(1 << 14) - 1, 0]);
}

#[test]
fn a_block_is_carried_along_its_vector_but_not_far() {
    // 64 eighths of a sample down are 8 samples: one 8x8 block.
    assert_eq!(project(4, 64, 1, 20, 0), Some(5));
    assert_eq!(project(4, 64, -1, 20, 0), Some(3));
    assert_eq!(project(4, -64, 1, 20, 0), Some(3));
    // Rows stay within their group of eight, columns may leave it by eight.
    assert_eq!(project(7, 64, 1, 20, 0), None);
    assert_eq!(project(7, 64, 1, 20, MAX_OFFSET_WIDTH), Some(8));
    assert_eq!(project(0, 64, -1, 20, MAX_OFFSET_WIDTH), None);
}
