use super::*;
use crate::testing::Writer;

/// Every codeword of `book`, written one after another, reads back as its own symbol.
fn reads_back<const D: usize>(huffman: &Huffman, book: &[(u32, u8, [i8; D])]) {
    let mut w = Writer::default();
    for &(code, len, _) in book {
        w.code(code, len);
    }
    let data = w.bytes();
    let mut bits = Bits::new(&data);
    for (symbol, &(_, len, _)) in book.iter().enumerate() {
        let before = bits.left();
        assert_eq!(huffman.read(&mut bits).unwrap(), symbol);
        assert_eq!(before - bits.left(), usize::from(len));
    }
}

#[test]
fn every_codeword_reads_back() {
    let b = books();
    reads_back(&b.spectral[0].0, &tables::BOOK_1);
    reads_back(&b.spectral[1].0, &tables::BOOK_2);
    reads_back(&b.spectral[2].0, &tables::BOOK_3);
    reads_back(&b.spectral[3].0, &tables::BOOK_4);
    reads_back(&b.spectral[4].0, &tables::BOOK_5);
    reads_back(&b.spectral[5].0, &tables::BOOK_6);
    reads_back(&b.spectral[6].0, &tables::BOOK_7);
    reads_back(&b.spectral[7].0, &tables::BOOK_8);
    reads_back(&b.spectral[8].0, &tables::BOOK_9);
    reads_back(&b.spectral[9].0, &tables::BOOK_10);
    reads_back(&b.spectral[10].0, &tables::BOOK_11);
    reads_back(
        &b.scale_factors,
        &tables::SCALE_FACTORS.map(|(c, l, d)| (c, l, [d])),
    );
    // Pairs fill the first two of four values.
    let [a, c] = tables::BOOK_5[0].2;
    assert_eq!(b.spectral[4].1[0], [a, c, 0, 0]);
}

#[test]
fn a_codeword_past_the_frame_is_truncated() {
    // Book 3's longest codeword, cut short.
    let longest = tables::BOOK_3.iter().max_by_key(|e| e.1).unwrap();
    let data = [(longest.0 >> (longest.1 - 8)) as u8];
    let mut bits = Bits::new(&data);
    assert!(books().spectral[2].0.read(&mut bits).is_err());
}
