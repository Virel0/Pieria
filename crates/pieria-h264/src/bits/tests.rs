use super::*;

#[test]
fn reads_exp_golomb_codes() {
    // 1 | 010 | 011 | 00100 | 0001000 | 1: ue 0, 1, 2, 3, 7, then se of "1" is 0.
    let data = [0b1010_0110, 0b0100_0001, 0b0001_0000];
    let mut b = Bits::new(&data, 0);
    assert_eq!([b.ue(), b.ue(), b.ue(), b.ue(), b.ue()], [0, 1, 2, 3, 7]);
    assert_eq!(b.se(), 0);
}

#[test]
fn signed_codes_alternate() {
    // codeNum 1, 2, 3, 4: se 1, −1, 2, −2.
    let data = [0b0100_1100, 0b1000_0101, 0b0000_0000];
    let mut b = Bits::new(&data, 0);
    assert_eq!([b.se(), b.se(), b.se(), b.se()], [1, -1, 2, -2]);
}

#[test]
fn finds_the_stop_bit_past_trailing_zeros() {
    // Two syntax bits, the stop bit, then a cabac_zero_word.
    let data = [0b1110_0000, 0, 0];
    let mut b = Bits::new(&data, 0);
    assert!(b.more_data());
    b.skip(2);
    assert!(!b.more_data());
    assert!(!b.overrun());
    b.skip(2);
    assert!(b.overrun());
    assert!(!b.past_data());
}

#[test]
fn a_code_too_long_reads_as_out_of_range() {
    let data = [0u8; 8];
    let mut b = Bits::new(&data, 0);
    assert_eq!(b.ue(), u32::MAX);
}
