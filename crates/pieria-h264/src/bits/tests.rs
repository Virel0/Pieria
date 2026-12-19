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

#[test]
fn bits_held_ahead_read_as_the_reader_does() {
    // Any bytes, read in fields of any size up to 32 bits from any place, to the end of the
    // data and past it: the same bits by both, and the reader left where the fields end.
    let mut seed = 0x6C07_8965u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for round in 0..500 {
        let len = (next() % 40) as usize;
        let data: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        let start = (next() % 70) as usize;
        let mut plain = Bits::new(&data, start);
        let mut reader = Bits::new(&data, start);
        let mut ahead = Ahead::new(&reader);
        for _ in 0..40 {
            assert_eq!(ahead.peek32(), plain.peek32(), "round {round}");
            match next() % 4 {
                0 => assert_eq!(ahead.bit(), plain.bit()),
                1 => {
                    let n = next() % 33;
                    assert_eq!(ahead.read(n), plain.read(n), "{n} bits");
                }
                2 => {
                    // As a code is looked up: through the trait both readers answer to.
                    let n = next() % 33;
                    Peek::skip(&mut ahead, n);
                    Peek::skip(&mut plain, n);
                    assert_eq!(Peek::peek32(&ahead), Peek::peek32(&plain));
                }
                _ => {
                    let n = 1 + next() % 8;
                    ahead.skip(n);
                    plain.skip(n);
                }
            }
        }
        ahead.end(&mut reader);
        assert_eq!(reader.position(), plain.position());
        assert_eq!(reader.overrun(), plain.overrun());
        assert_eq!(reader.past_data(), plain.past_data());
    }
}
