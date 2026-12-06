use super::*;

#[test]
fn numbers_are_a_length_then_their_lower_bits() {
    // 0; 1; then 5: three ones, a zero, then 01 (the bits below the top one, lowest first).
    let mut bits = Bits::new(&[0b1011_1010, 0]);
    assert_eq!(number(&mut bits).unwrap(), 0);
    assert_eq!(number(&mut bits).unwrap(), 1);
    assert_eq!(number(&mut bits).unwrap(), 5);
    // A length of 32 makes ffmpeg's decoder give its block as silence.
    let mut bits = Bits::new(&[0xFF; 6]);
    assert!(number(&mut bits).is_err());
}

#[test]
fn counts_of_ones_escape_only_at_exactly_16() {
    // 17 ones and a zero count 17; 16 and a zero are followed by a number (here 1).
    let mut bits = Bits::new(&[0xFF, 0xFF, 0x01, 0b0000_0000]);
    assert_eq!(count_ones(&mut bits), 17);
    let mut bits = Bits::new(&[0xFF, 0xFF, 0x00]);
    assert_eq!(count_ones(&mut bits), 16);
    // 40 ones stop at 33.
    let mut bits = Bits::new(&[0xFF; 5]);
    assert_eq!(count_ones(&mut bits), 33);
}

#[test]
fn codes_take_one_bit_more_only_past_the_extras() {
    // Codes 0 to 5: 3 bits wide, two extras, so 0 and 1 take two bits and the rest three.
    let mut bits = Bits::new(&[0b0000_0001]);
    assert_eq!(code(&mut bits, 5), 1);
    let mut bits = Bits::new(&[0b0000_0111]);
    assert_eq!(code(&mut bits, 5), 5);
    let mut bits = Bits::new(&[0]);
    assert_eq!(code(&mut bits, 0), 0);
}

#[test]
fn medians_move_up_by_fives_and_down_by_twos() {
    let mut m = [1024, 1024, 1024];
    assert_eq!(range(&mut m, 0), (0, 64));
    assert_eq!(m, [1024 - 2 * 8, 1024, 1024]);
    let mut m = [1024, 1024, 1024];
    assert_eq!(range(&mut m, 3), (65 * 3, 65 * 4 - 1));
    assert_eq!(m, [1024 + 5 * 9, 1024 + 5 * 17, 1024 + 5 * 33]);
}

#[test]
fn silence_is_a_run_of_zeros() {
    // With every median 0, a run of 16 zeros: five ones, a zero, then 0000.
    let mut bits = Bits::new(&[0b0001_1111, 0]);
    let mut out = [7; 16];
    Words::new([[0; 3]; 2])
        .decode(&mut bits, &mut out, true)
        .unwrap();
    assert_eq!(out, [0; 16]);
}
