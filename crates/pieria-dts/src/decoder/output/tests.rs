use super::*;

#[test]
fn dynamic_range_by_subframe() {
    // Two subframes of 8 slots: D.4's index 127 is 0 dB, 87 is −10 dB; a scale of 0.5 halves
    // the decibels.
    let ranges = Ranges(
        std::array::from_fn(|i| match i {
            0 => (0, 8, Some(127)),
            1 => (8, 8, Some(87)),
            _ => (0, 0, None),
        }),
        2,
    );
    let mut out = vec![1.0f32; 16 * BANDS];
    range_control(1.0, &ranges, &mut out);
    assert!(out[..8 * BANDS].iter().all(|&x| x == 1.0));
    assert!(
        out[8 * BANDS..]
            .iter()
            .all(|&x| (x - 0.316_227_77).abs() < 1e-6)
    );
    let mut half = vec![1.0f32; 16 * BANDS];
    range_control(0.5, &ranges, &mut half);
    assert!((half[8 * BANDS] - 0.562_341_3).abs() < 1e-6);
    let mut off = vec![1.0f32; 16 * BANDS];
    range_control(0.0, &ranges, &mut off);
    assert!(off.iter().all(|&x| x == 1.0));
}
