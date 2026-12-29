use super::{Book, sv7, sv8};
use crate::bits::Bits;

/// Every 16 bits a codebook could meet, read by its table and by its rows alone.
fn check(name: &str, book: &Book) {
    for next in 0..=u16::MAX {
        let data = next.to_be_bytes();
        let mut bits = Bits::new(&data);
        let value = book.read(&mut bits);
        let (len, expected) = book.search(next);
        assert_eq!(
            (bits.position(), value),
            (len.into(), expected.into()),
            "{name} {next:#x}"
        );
    }
}

/// How much of all codes the rows' codewords take up, in 65536ths: all of it for a whole book.
fn taken(book: &Book) -> u32 {
    let mut next = 0u32;
    let mut count = 0;
    while next < 1 << 16 {
        next += 1 << (16 - book.search(next as u16).0);
        count += 1;
    }
    assert!(count > 1);
    next
}

#[test]
fn every_codebook_reads_the_same_by_its_table_and_by_its_rows() {
    let old = sv7();
    let singles = [&old.header, &old.shared, &old.scale];
    let new = sv8();
    let more = [&new.bands, &new.q1, &new.q9_up];
    let pairs = [&new.quantizer, &new.shared, &new.scale, &new.q2, &new.pairs];
    let books = singles
        .into_iter()
        .chain(more)
        .chain(old.samples.iter().flatten())
        .chain(pairs.into_iter().flatten())
        .chain(new.singles.iter().flatten());
    for (index, book) in books.enumerate() {
        check(&index.to_string(), book);
        assert_eq!(taken(book), 1 << 16, "{index}");
    }
}
