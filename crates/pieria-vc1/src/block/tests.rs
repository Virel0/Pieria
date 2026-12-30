use super::*;
use crate::tables::TABLES;

#[test]
fn dc_differentials_grow_at_fine_quantizers() {
    let table = &TABLES.dc[0];
    // Table 173: 0b001 over... the code `1` (1 bit) is a difference of 0.
    let mut bits = Bits::new(&[0b1000_0000], 0);
    assert_eq!(dc_differential(&mut bits, table, 8), Ok(0));
    // `01` is 1; then the sign. At a quantizer of 1 two more bits come first: 1 × 4 + 2 - 3.
    let mut bits = Bits::new(&[0b0110_0000], 0);
    assert_eq!(dc_differential(&mut bits, table, 8), Ok(-1));
    let mut bits = Bits::new(&[0b0110_0000], 0);
    assert_eq!(dc_differential(&mut bits, table, 1), Ok(3));
    assert_eq!(bits.position(), 5);
}

#[test]
fn coefficients_stop_at_the_last_and_never_pass_the_block() {
    let set = TABLES.coding_set(false, 1, 20);
    let mut escape = Escape::new(false);
    // Zeros are no last coefficient before the data ends: whatever they read, the block's
    // size bounds it.
    let zeros = [0u8; 64];
    let mut bits = Bits::new(&zeros, 0);
    let mut placed = Vec::new();
    let read = coefficients(&mut bits, set, &mut escape, 0, 16, |i, l| {
        placed.push((i, l))
    });
    assert!(read.is_err() || placed.iter().all(|p| p.0 < 16));
    assert!(placed.iter().all(|p| p.0 < 16));
}
