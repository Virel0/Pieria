use super::*;

#[test]
fn a_block_of_one_coefficient_is_even() {
    for c in [-2000, -5, -4, 0, 3, 4, 5, 1999] {
        let mut block = [0; 16];
        block[0] = c;
        assert_eq!(residue(&block), [(c + 4) >> 3; 16]);
        let mut second = [0; 16];
        second[0] = c;
        assert_eq!(second_order(&second), [(c + 3) >> 3; 16]);
        let (mut whole, mut first) = ([100; 64], [100; 64]);
        add(&block, &mut whole, 18, 16);
        add_firsts(&[c], &mut first, 18, 16);
        assert_eq!(whole, first);
    }
}

#[test]
fn a_row_and_a_column_of_coefficients_give_each_other_s_turned_round() {
    let mut row = [0; 16];
    row[..4].copy_from_slice(&[40, -300, 77, 1200]);
    let mut column = [0; 16];
    for i in 0..4 {
        column[4 * i] = row[i];
    }
    let (row, column) = (residue(&row), residue(&column));
    for i in 0..16 {
        assert!((row[i] - column[i % 4 * 4 + i / 4]).abs() <= 1, "{i}");
    }
}

#[test]
fn sums_past_16_bits_wrap() {
    // What the specification's registers of 16 bits do; no encoder's stream comes here.
    let _ = residue(&[i16::MAX; 16]);
    let _ = residue(&[i16::MIN; 16]);
    let _ = second_order(&[i16::MIN; 16]);
}
