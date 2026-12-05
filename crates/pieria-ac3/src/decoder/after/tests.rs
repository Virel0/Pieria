use super::*;

#[test]
fn dynamic_range_codes_as_tables_6_29_and_6_30() {
    // 0000 0000 is unity; 111 is no shift, so 1110 0000 halves; 011 11111 is just under 24 dB.
    assert_eq!(dynrng_gain(0x00), 1.0);
    assert_eq!(dynrng_gain(0xe0), 0.5);
    assert_eq!(dynrng_gain(0x80), 1.0 / 16.0);
    assert_eq!(dynrng_gain(0x7f), 16.0 * 63.0 / 64.0);
    assert_eq!(dynrng_gain(0x10), 1.5);
    assert_eq!(compr_gain(0xf0), 0.5);
    assert_eq!(compr_gain(0x00), 1.0);
    assert_eq!(compr_gain(0x7f), 256.0 * 31.0 / 32.0);
}
