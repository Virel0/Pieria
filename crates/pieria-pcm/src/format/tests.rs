use super::*;

#[test]
fn wave_masks() {
    assert_eq!(wave_order(0, 2), None);
    assert_eq!(wave_order(0x3, 2), Some(vec![L, R]));
    // 7.1.4: the 7.1 speakers and the four top corners.
    let order = wave_order(0x2D63F, 12).unwrap();
    assert_eq!(order, [L, R, C, LFE1, LSR, RSR, LSS, RSS, LH, RH, LHR, RHR]);
    // The centres, back centre and top centre.
    assert_eq!(wave_order(0x9C4, 4), Some(vec![C, LC, RC, CS]));
    // Reserved bits give no speaker; channels past the mask get none either.
    assert_eq!(wave_order(0x4_0001, 3), Some(vec![L, 0, 0]));
    assert_eq!(wave_order(0x800, 1).as_deref().map(mask_of), Some(OH));
}

#[test]
fn defaults() {
    assert_eq!(default_order(1, false), Some(vec![C]));
    assert_eq!(default_order(2, true), Some(vec![L, R]));
    assert_eq!(default_order(3, true), Some(vec![L, R, C]));
    assert_eq!(default_order(3, false), None);
    assert_eq!(default_order(4, true), None);
}

#[test]
fn widths() {
    assert_eq!(Encoding::Unsigned8.bytes(), 1);
    let f64be = Encoding::Float {
        bytes: 8,
        big_endian: true,
    };
    assert!(f64be.is_float() && f64be.bytes() == 8);
}
