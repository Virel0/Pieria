use super::*;

fn bits_of(text: &str) -> Vec<u8> {
    let mut out = vec![0u8; text.len().div_ceil(8) + 4];
    for (i, c) in text.chars().enumerate() {
        if c == '1' {
            out[i / 8] |= 0x80 >> (i % 8);
        }
    }
    out
}

#[test]
fn decodes_table_1_and_signs() {
    // Table 1's measured codes: 1 is (0, 0), 01 (1, 0), 001 (0, 1), 000 (1, 1); signs follow.
    let data = bits_of("1010001100001");
    let book = &books().pairs[1].as_ref().unwrap().0;
    let mut bits = Bits::new(&data, 0);
    let mut out = [0i32; 2];
    for want in [[0, 0], [1, 0], [0, -1], [1, -1]] {
        pair(&mut bits, book, 0, &mut out);
        assert_eq!(out, want);
    }
    assert_eq!(bits.pos(), 13);
}

#[test]
fn every_code_decodes_to_its_values() {
    for (index, table) in PAIR_TABLES.iter().enumerate() {
        let Some((codes, _)) = table else { continue };
        let book = &books().pairs[index].as_ref().unwrap().0;
        for &(code, len, value) in codes.iter() {
            let text: String = (0..len)
                .rev()
                .map(|i| if code >> i & 1 == 1 { '1' } else { '0' })
                .collect();
            let data = bits_of(&text);
            let mut bits = Bits::new(&data, 0);
            assert_eq!(book.decode(&mut bits), value, "table {index} code {text}");
            assert_eq!(bits.pos(), usize::from(len));
        }
    }
}

#[test]
fn reads_linbits_before_the_sign() {
    // Table 16's (15, 0) code, one linbit 1, then sign 1: -16.
    let codes = &PAIR_TABLES[16].unwrap().0;
    let &(code, len, _) = codes.iter().find(|c| c.2 == 0xF0).unwrap();
    let text: String = (0..len)
        .rev()
        .map(|i| if code >> i & 1 == 1 { '1' } else { '0' })
        .collect();
    let data = bits_of(&(text + "11"));
    let (book, linbits) = books().pairs[16].as_ref().unwrap();
    let mut bits = Bits::new(&data, 0);
    let mut out = [0i32; 2];
    pair(&mut bits, book, *linbits, &mut out);
    assert_eq!(out, [-16, 0]);
}
