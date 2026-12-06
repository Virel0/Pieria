use super::*;

#[test]
fn integers_become_floats_of_the_largest_exponent() {
    let info = FloatInfo::from([0, 0, 127, 127]);
    // 2^23 at exponent 127 is 1.0; half of it, 0.5; zero stays zero.
    let mut v = [0x80_0000, 0x40_0000, -0x80_0000, 0];
    let _ = rebuild(&mut v, &info, None);
    let floats: Vec<f32> = v.iter().map(|&b| f32::from_bits(b as u32)).collect();
    assert_eq!(floats, [1.0, 0.5, -1.0, 0.0]);
}

#[test]
fn ones_fill_the_bits_shifted_in_where_the_flags_say() {
    let info = FloatInfo::from([SHIFT_ONES, 0, 127, 127]);
    let mut v = [1];
    let _ = rebuild(&mut v, &info, None);
    // 1 shifted up 23 places, ones below it: 2^-23 · (2^24 - 1) · 2^-? as a float of exponent
    // 127 - 23 with every mantissa bit set.
    assert_eq!(v[0] as u32, (127 - 23) << 23 | 0x7F_FFFF);
}

#[test]
fn infinities_are_two_to_the_24() {
    let info = FloatInfo::from([0, 0, 127, 127]);
    let mut v = [SPECIAL, -SPECIAL];
    let _ = rebuild(&mut v, &info, None);
    assert_eq!(f32::from_bits(v[0] as u32), f32::INFINITY);
    assert_eq!(f32::from_bits(v[1] as u32), f32::NEG_INFINITY);
}
