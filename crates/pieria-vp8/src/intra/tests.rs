use super::*;

/// The 4x4 block `mode` predicts from these samples.
fn block(mode: u8, corner: u8, above: [u8; 8], left: [u8; 4]) -> [[u8; 4]; 4] {
    let mut plane = [0; 64];
    subblock(mode, (corner, &above, &left), &mut plane, 9, 16);
    std::array::from_fn(|y| std::array::from_fn(|x| plane[9 + y * 16 + x]))
}

#[test]
fn every_mode_of_a_subblock_keeps_an_even_surround_even() {
    for mode in 0..10 {
        assert_eq!(block(mode, 77, [77; 8], [77; 4]), [[77; 4]; 4], "{mode}");
    }
}

#[test]
fn slanted_modes_follow_a_slope() {
    // Samples that grow by 8 to the right: along the diagonal down and left they are those above.
    let above = [8, 16, 24, 32, 40, 48, 56, 64];
    let down_left = block(sub::LD, 0, above, [0; 4]);
    assert_eq!(down_left[0], [16, 24, 32, 40]);
    assert_eq!(down_left[3], [40, 48, 56, 62]);
    // And the other diagonal goes through the corner.
    let down_right = block(sub::RD, 40, [48, 56, 64, 72, 0, 0, 0, 0], [32, 24, 16, 8]);
    assert_eq!(down_right[0], [40, 48, 56, 64]);
    assert_eq!(down_right[3], [16, 24, 32, 40]);
}

#[test]
fn the_mean_is_taken_of_the_sides_there_are() {
    let mean = |inside| {
        let mut plane = [0; 64];
        let around = Around {
            corner: 0,
            above: &[10; 4],
            left: &[21; 4],
            inside,
        };
        whole::<4>(intra::DC, &around, &mut plane, 0, 16);
        assert!(plane.chunks(16).all(|line| line[..4] == [plane[0]; 4]));
        plane[0]
    };
    assert_eq!(mean([true, true]), 16);
    assert_eq!(mean([true, false]), 10);
    assert_eq!(mean([false, true]), 21);
    assert_eq!(mean([false, false]), 128);
}
