use super::*;
use crate::testing::Writer;

/// Decodes `count` symbols from `data` with a table for `lengths`.
fn decode_all(lengths: &[u8], root: u32, data: &[u8], count: usize) -> Result<Vec<u32>, Error> {
    let table = Table::new(lengths, root, 0)?;
    let mut bits = Bits::new(data, 0);
    (0..count)
        .map(|_| table.decode(&mut bits).map(value))
        .collect()
}

#[test]
fn decodes_the_rfcs_example_code() {
    // RFC 1951, section 3.2.2: lengths (3, 3, 3, 3, 3, 2, 4, 4) give A 010, B 011, C 100,
    // D 101, E 110, F 00, G 1110, H 1111.
    let lengths = [3, 3, 3, 3, 3, 2, 4, 4];
    let data = Writer::default()
        .code(0b00, 2)
        .code(0b010, 3)
        .code(0b011, 3)
        .code(0b1111, 4)
        .code(0b1110, 4)
        .code(0b100, 3)
        .code(0b101, 3)
        .code(0b110, 3)
        .finish();
    let got = decode_all(&lengths, 10, &data, 8).unwrap();
    assert_eq!(got, [5, 0, 1, 7, 6, 2, 3, 4]);
}

#[test]
fn decodes_codes_longer_than_the_root_table_through_second_tables() {
    // Symbol n is n + 1 bits long, the last two 15: codes 0, 10, 110, ... 111111111111111.
    let mut lengths: Vec<u8> = (1..=15).collect();
    lengths.push(15);
    let mut w = Writer::default();
    for (symbol, &len) in lengths.iter().enumerate() {
        let ones = (1u32 << len) - 1;
        let code = if symbol == 15 { ones } else { ones - 1 };
        w = w.code(code, u32::from(len));
    }
    let data = w.finish();
    for root in [4, 8, 10] {
        let got = decode_all(&lengths, root, &data, 16).unwrap();
        assert_eq!(got, (0..16).collect::<Vec<u32>>(), "root {root}");
    }
}

#[test]
fn refuses_oversubscribed_and_incomplete_codes() {
    let what = |lengths: &[u8]| match Table::new(lengths, 10, 7) {
        Err(Error::Invalid { at: 7, what }) => what,
        other => panic!("{other:?}"),
    };
    assert_eq!(what(&[1, 1, 1]), "an oversubscribed Huffman code");
    assert_eq!(what(&[1, 2, 2, 3]), "an oversubscribed Huffman code");
    assert_eq!(what(&[2, 2, 2]), "an incomplete Huffman code");
    assert_eq!(what(&[1, 2]), "an incomplete Huffman code");
    assert_eq!(what(&[2]), "an incomplete Huffman code");
    assert_eq!(what(&[16]), "a Huffman code longer than 15 bits");
}

#[test]
fn takes_a_lone_one_bit_code_and_no_codes_but_refuses_reading_what_they_lack() {
    // A lone code is 0; 1 is unused.
    let ones = [0xFF; 4];
    assert_eq!(
        decode_all(&[0, 1], 10, &[0x00, 0, 0, 0], 3).unwrap(),
        [1, 1, 1]
    );
    assert!(matches!(
        decode_all(&[0, 1], 10, &ones, 1),
        Err(Error::Invalid { .. })
    ));
    assert!(matches!(
        decode_all(&[0, 0], 10, &ones, 1),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn says_the_data_ended_when_a_code_runs_out_of_bits() {
    // F and A, then three of H's four bits, which fill the byte, then nothing.
    let lengths = [3, 3, 3, 3, 3, 2, 4, 4];
    let data = Writer::default()
        .code(0b00, 2)
        .code(0b010, 3)
        .code(0b111, 3)
        .finish();
    let got = decode_all(&lengths, 10, &data, 3);
    assert_eq!(got, Err(Error::Truncated { at: 1 }));
}
