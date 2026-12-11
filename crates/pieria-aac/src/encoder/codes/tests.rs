use super::*;
use crate::bits::Bits;
use crate::ics::read_band;

/// A run of values from a small generator, each at most `most` in magnitude.
fn values(n: usize, most: i32, seed: u32) -> Vec<i32> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x % (2 * most as u32 + 1)) as i32 - most
        })
        .collect()
}

#[test]
fn every_book_writes_what_the_decoder_reads_in_the_bits_counted() {
    for b in 1..=11u8 {
        let book = book(b).unwrap();
        for (seed, most) in [(1, book.largest), (7, 1), (99, book.largest)] {
            let most = if b == 11 && seed == 99 { MOST } else { most };
            let lines = values(64, most, seed + u32::from(b));
            let mut w = Writer::default();
            book.write(&mut w, &lines);
            let len = w.len();
            assert_eq!(len as u32, book.bits(&lines), "book {b}");
            let bytes = w.finish();
            let mut back = vec![0i32; 64];
            let mut r = Bits::new(&bytes);
            read_band(&mut r, b, &mut back).unwrap();
            assert_eq!(back, lines, "book {b}");
            assert_eq!(bytes.len() * 8 - r.left(), len, "book {b}");
        }
    }
}

#[test]
fn the_first_book_holds_its_magnitudes() {
    for most in 1..=MOST {
        let b = first_book(most);
        let largest = book(b).unwrap().largest;
        assert!(most <= largest || b == 11, "{most}");
    }
}

#[test]
fn scale_factor_codes_cover_every_difference() {
    for d in -60..=60 {
        let mut w = Writer::default();
        write_scale(&mut w, d);
        assert_eq!(w.len() as u32, scale_bits(d));
        let bytes = w.finish();
        let symbol = crate::huffman::books()
            .scale_factors
            .read(&mut Bits::new(&bytes))
            .unwrap();
        assert_eq!(crate::huffman::scale_factor(symbol), d);
    }
}
