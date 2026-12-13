use super::{BitWriter, le, leb128};

/// Reads `f(n)` from `bytes` at bit `at`, as 8.1 does.
fn f(bytes: &[u8], at: &mut usize, n: u32) -> u32 {
    let mut x = 0;
    for _ in 0..n {
        let bit = (bytes[*at / 8] >> (7 - *at % 8)) & 1;
        x = 2 * x + u32::from(bit);
        *at += 1;
    }
    x
}

/// `uvlc()` as 4.10.3 parses it.
fn uvlc(bytes: &[u8], at: &mut usize) -> u64 {
    let mut leading = 0;
    while f(bytes, at, 1) == 0 {
        leading += 1;
    }
    if leading >= 32 {
        return (1 << 32) - 1;
    }
    u64::from(f(bytes, at, leading)) + (1 << leading) - 1
}

/// `ns(n)` as 4.10.7 parses it.
fn ns(bytes: &[u8], at: &mut usize, n: u32) -> u32 {
    let w = 32 - n.leading_zeros();
    let m = (1 << w) - n;
    let v = f(bytes, at, w - 1);
    if v < m {
        return v;
    }
    (v << 1) - m + f(bytes, at, 1)
}

#[test]
fn fixed_width_numbers_go_most_significant_first() {
    let mut w = BitWriter::new();
    w.f(3, 0b101);
    w.f(9, 0x1ff);
    w.flag(false);
    assert_eq!(w.position(), 13);
    assert_eq!(w.into_bytes(), [0b1011_1111, 0b1111_0000]);
}

#[test]
fn uvlc_round_trips_through_the_parsing_process() {
    let values = [0, 1, 2, 3, 6, 7, 100, 65_535, (1 << 31) + 5, u32::MAX - 1];
    let mut w = BitWriter::new();
    for &v in &values {
        w.uvlc(v);
    }
    let bytes = w.into_bytes();
    let mut at = 0;
    for &v in &values {
        assert_eq!(uvlc(&bytes, &mut at), u64::from(v));
    }
}

#[test]
fn uvlc_of_zero_is_a_single_one() {
    let mut w = BitWriter::new();
    w.uvlc(0);
    w.uvlc(1);
    // 1, then 010.
    assert_eq!(w.into_bytes(), [0b1010_0000]);
}

#[test]
fn ns_matches_the_specification_table_for_five() {
    // 4.10.7's table: 00, 01, 10, 110, 111.
    let codes = [(0, "00"), (1, "01"), (2, "10"), (3, "110"), (4, "111")];
    for (value, code) in codes {
        let mut w = BitWriter::new();
        w.ns(5, value);
        let bits = w.position();
        let bytes = w.into_bytes();
        let mut at = 0;
        let written: String = (0..bits)
            .map(|_| if f(&bytes, &mut at, 1) == 1 { '1' } else { '0' })
            .collect();
        assert_eq!(written, code, "value {value}");
    }
}

#[test]
fn ns_round_trips_for_every_value_below_n() {
    for n in 1..70 {
        let mut w = BitWriter::new();
        for v in 0..n {
            w.ns(n, v);
        }
        let bytes = w.into_bytes();
        let mut at = 0;
        for v in 0..n {
            if n > 1 {
                assert_eq!(ns(&bytes, &mut at, n), v, "n {n}");
            }
        }
    }
}

#[test]
fn su_keeps_the_sign_in_the_top_bit() {
    let mut w = BitWriter::new();
    w.su(7, -1);
    w.su(7, 63);
    w.su(7, -64);
    let bytes = w.into_bytes();
    let mut at = 0;
    let signed = |v: u32| {
        if v & 64 != 0 {
            v as i32 - 128
        } else {
            v as i32
        }
    };
    assert_eq!(signed(f(&bytes, &mut at, 7)), -1);
    assert_eq!(signed(f(&bytes, &mut at, 7)), 63);
    assert_eq!(signed(f(&bytes, &mut at, 7)), -64);
}

#[test]
fn trailing_bits_end_with_a_one_then_zeros() {
    let mut w = BitWriter::new();
    w.f(2, 0b11);
    w.trailing_bits();
    assert_eq!(w.into_bytes(), [0b1110_0000]);
    let mut w = BitWriter::new();
    w.f(8, 0xab);
    w.trailing_bits();
    assert_eq!(w.into_bytes(), [0xab, 0x80]);
}

#[test]
fn leb128_and_le_follow_4_10() {
    let mut out = Vec::new();
    leb128(0, &mut out);
    leb128(127, &mut out);
    leb128(128, &mut out);
    leb128(300, &mut out);
    assert_eq!(out, [0x00, 0x7f, 0x80, 0x01, 0xac, 0x02]);
    let mut out = Vec::new();
    le(3, 0x01_0203, &mut out);
    assert_eq!(out, [0x03, 0x02, 0x01]);
}
