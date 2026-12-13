use super::*;

/// Bytes holding `bits`, a string of 0s and 1s, then a stop bit.
fn bytes(bits: &str) -> Vec<u8> {
    let mut s: String = bits.chars().filter(|c| !c.is_whitespace()).collect();
    s.push('1');
    while !s.len().is_multiple_of(8) {
        s.push('0');
    }
    s.as_bytes()
        .chunks(8)
        .map(|c| c.iter().fold(0u8, |v, &b| v << 1 | (b - b'0')))
        .collect()
}

#[test]
fn decodes_a_block_with_trailing_ones_and_runs() {
    // Coefficients 0, 3, −1, 0, 0, −1, 1, 0, 1 in scan order at nC 0: coeff_token (3 ones,
    // 5 coefficients), the ones' signs, −1 and 3 as levels, total_zeros 4, then the runs.
    let data = bytes("0000100 001 01 0010 110 10 11 01 1");
    let mut b = crate::bits::Bits::new(&data, 0);
    let mut coeffs = [0; 16];
    assert_eq!(residual_block(&mut b, 0, 16, &mut coeffs), Ok(5));
    assert_eq!(&coeffs[..10], &[0, 3, -1, 0, 0, -1, 1, 0, 1, 0]);
    assert!(!b.more_data());
}

#[test]
fn decodes_chroma_dc_and_an_empty_block() {
    // nC −1: coeff_token (1 one, 1 coefficient) is "1", its sign, total_zeros 2 ("001").
    let data = bytes("1 1 001");
    let mut b = crate::bits::Bits::new(&data, 0);
    let mut coeffs = [0; 4];
    assert_eq!(residual_block(&mut b, -1, 4, &mut coeffs), Ok(1));
    assert_eq!(coeffs, [0, 0, -1, 0]);
    let data = bytes("11");
    let mut b = crate::bits::Bits::new(&data, 0);
    assert_eq!(residual_block(&mut b, 2, 16, &mut coeffs), Ok(0));
}

#[test]
fn refuses_more_coefficients_than_room() {
    // At nC 8 and above, a fixed 6-bit token: TotalCoeff 15 with no ones, more than a block of
    // four holds.
    let data = bytes("111000");
    let mut b = crate::bits::Bits::new(&data, 0);
    let mut coeffs = [0; 16];
    assert!(residual_block(&mut b, 8, 4, &mut coeffs).is_err());
}

#[test]
fn escapes_large_levels() {
    // One coefficient, no trailing one (nC 0: "000101"), level_prefix 15 with a 12-bit suffix
    // at suffixLength 0: levelCode is 15 + 15 + 2 + the suffix, and a level of 1000 is
    // levelCode 1998.
    let code: u32 = 1998 - 32;
    let level = format!("{}1{:012b}", "0".repeat(15), code);
    let data = bytes(&format!("000101 {level} 1"));
    let mut b = crate::bits::Bits::new(&data, 0);
    let mut coeffs = [0; 16];
    assert_eq!(residual_block(&mut b, 0, 16, &mut coeffs), Ok(1));
    assert_eq!(coeffs[0], 1000);
}

#[test]
fn refuses_negative_nc_other_than_chroma_dc() {
    let data = bytes("1");
    let mut b = crate::bits::Bits::new(&data, 0);
    let mut coeffs = [0; 16];
    assert!(residual_block(&mut b, -2, 16, &mut coeffs).is_err());
}
