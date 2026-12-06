use super::*;

const CODER: Coder = Coder {
    pb: 40,
    mb: 10,
    kb: 14,
};

#[test]
fn even_values_are_positive_and_odd_ones_negative() {
    assert_eq!([0, 1, 2, 3, 4].map(unfold), [0, -1, 1, -2, 2]);
    assert_eq!(unfold(u32::MAX), i32::MIN);
}

#[test]
fn reads_prefixes_remainders_and_whole_values() {
    // k = 3, m = 7: one 1, its 0, then 010 (remainder 1, written as 2) is 7 + 1; a 0 and 00 is
    // 0, the remainder's last bit not written; nine ones then 16 bits are the value whole.
    let mut bits = Bits::new(&[0b1001_0000, 0xFF, 0b1000_0000, 0x12, 0x80]);
    assert_eq!(value(&mut bits, 3, 16), 8);
    assert_eq!(value(&mut bits, 3, 16), 0);
    assert_eq!(bits.pos(), 8);
    assert_eq!(value(&mut bits, 3, 16), 0x25);
    assert_eq!(bits.pos(), 33);
}

#[test]
fn a_low_history_starts_a_run_of_zeros() {
    // ffmpeg's silent mono frame (`docs/observations/alac-entropy.md`): one zero, then a run
    // of 4,095, its count written whole after nine ones.
    let data = [0x00, 0xFF, 0x87, 0xFF, 0xF0];
    let mut bits = Bits::new(&data);
    bits.skip(7);
    let mut out = [1; 4096];
    residuals(&mut bits, &mut out, 16, CODER).unwrap();
    assert!(out.iter().all(|&s| s == 0));
    assert_eq!(bits.read(3), 7, "the end tag follows");
    // A run past the frame's end.
    let mut bits = Bits::new(&data);
    bits.skip(7);
    let mut short = [0; 100];
    assert!(residuals(&mut bits, &mut short, 16, CODER).is_err());
}

#[test]
fn refuses_a_setup_without_a_parameter() {
    let mut bits = Bits::new(&[0]);
    let coder = Coder { kb: 0, ..CODER };
    assert!(residuals(&mut bits, &mut [0; 4], 16, coder).is_err());
}
