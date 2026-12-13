use super::*;

/// Every symbol used gets a code of at most 16 bits, the codes are a prefix code with room
/// left (no code all ones), and an unused symbol has none.
fn check(counts: &Counts) -> Table {
    let t = Table::optimal(counts);
    let used = counts.iter().filter(|&&c| c > 0).count();
    assert_eq!(t.values.len(), used);
    assert_eq!(t.bits.iter().map(|&b| usize::from(b)).sum::<usize>(), used);
    let mut kraft = 0.0;
    for (symbol, &count) in counts.iter().enumerate() {
        let (code, length) = t.code(symbol as u8);
        if count == 0 {
            assert_eq!(length, 0);
            continue;
        }
        assert!(
            (1..=16).contains(&length),
            "symbol {symbol} has {length} bits"
        );
        assert_ne!(u32::from(code), (1 << length) - 1, "an all-ones code");
        kraft += 0.5_f64.powi(i32::from(length));
    }
    assert!(kraft < 1.0 || used == 0);
    t
}

#[test]
fn one_symbol_gets_one_bit() {
    let mut counts = [0; 256];
    counts[7] = 1000;
    let t = check(&counts);
    assert_eq!(t.code(7), (0, 1));
}

#[test]
fn common_symbols_get_short_codes() {
    let mut counts = [0; 256];
    counts[0] = 100;
    counts[1] = 50;
    counts[2] = 25;
    counts[3] = 25;
    let t = check(&counts);
    // With the reserved symbol: lengths 1, 2, 3 and 4 (the reserved one also 4).
    assert_eq!(t.code(0).1, 1);
    assert_eq!(t.code(1).1, 2);
    assert_eq!(t.code(2).1.max(t.code(3).1), 4);
    assert_eq!(t.values, [0, 1, 2, 3]);
}

#[test]
fn long_codes_are_limited_to_16_bits() {
    // Counts that double, so a plain Huffman code would run to 40 bits.
    let mut counts = [0; 256];
    for (i, c) in counts.iter_mut().take(32).enumerate() {
        *c = 1 << i.min(31);
    }
    let t = check(&counts);
    assert!(t.bits.iter().any(|&b| b > 0));
    let all: Counts = [1; 256];
    check(&all);
    check(&[0; 256]);
}

#[test]
fn categories_follow_tables_f1_and_f2() {
    assert_eq!(category(0), (0, 0));
    assert_eq!(category(1), (1, 1));
    assert_eq!(category(-1), (1, 0));
    assert_eq!(category(-3), (2, 0));
    assert_eq!(category(5), (3, 5));
    assert_eq!(category(-5), (3, 2));
    assert_eq!(category(1023), (10, 1023));
    assert_eq!(category(-2047), (11, 0));
    assert_eq!(category(2047), (11, 2047));
}

#[test]
fn bits_stuff_a_zero_after_ff_and_pad_with_ones() {
    let mut b = Bits::default();
    b.put(0xFF, 8);
    b.put(0x1, 2);
    b.pad();
    assert_eq!(b.out, [0xFF, 0x00, 0x7F]);
    let mut b = Bits::default();
    b.put(0b101, 3);
    b.put(0x1FFF, 13);
    assert_eq!(b.out, [0xBF, 0xFF, 0x00]);
}
