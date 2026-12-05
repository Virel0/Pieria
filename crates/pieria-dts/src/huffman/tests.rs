use super::*;

/// Every book as printed, with its name and its decoding tree.
fn all() -> Vec<(&'static str, &'static [Code], Book)> {
    vec![
        ("A3", &A3, built::A3),
        ("A4", &A4, built::A4),
        ("B4", &B4, built::B4),
        ("C4", &C4, built::C4),
        ("D4", &D4, built::D4),
        ("A5", &A5, built::A5),
        ("B5", &B5, built::B5),
        ("C5", &C5, built::C5),
        ("A7", &A7, built::A7),
        ("B7", &B7, built::B7),
        ("C7", &C7, built::C7),
        ("A9", &A9, built::A9),
        ("B9", &B9, built::B9),
        ("C9", &C9, built::C9),
        ("A12", &A12, built::A12),
        ("B12", &B12, built::B12),
        ("C12", &C12, built::C12),
        ("D12", &D12, built::D12),
        ("E12", &E12, built::E12),
        ("A13", &A13, built::A13),
        ("B13", &B13, built::B13),
        ("C13", &C13, built::C13),
        ("A17", &A17, built::A17),
        ("B17", &B17, built::B17),
        ("C17", &C17, built::C17),
        ("D17", &D17, built::D17),
        ("E17", &E17, built::E17),
        ("F17", &F17, built::F17),
        ("G17", &G17, built::G17),
        ("A25", &A25, built::A25),
        ("B25", &B25, built::B25),
        ("C25", &C25, built::C25),
        ("D25", &D25, built::D25),
        ("E25", &E25, built::E25),
        ("F25", &F25, built::F25),
        ("G25", &G25, built::G25),
        ("A33", &A33, built::A33),
        ("B33", &B33, built::B33),
        ("C33", &C33, built::C33),
        ("D33", &D33, built::D33),
        ("E33", &E33, built::E33),
        ("F33", &F33, built::F33),
        ("G33", &G33, built::G33),
        ("A65", &A65, built::A65),
        ("B65", &B65, built::B65),
        ("C65", &C65, built::C65),
        ("D65", &D65, built::D65),
        ("E65", &E65, built::E65),
        ("F65", &F65, built::F65),
        ("G65", &G65, built::G65),
        ("SA129", &SA129, built::SA129),
        ("SB129", &SB129, built::SB129),
        ("SC129", &SC129, built::SC129),
        ("SD129", &SD129, built::SD129),
        ("SE129", &SE129, built::SE129),
        ("A129", &A129, built::A129),
        ("B129", &B129, built::B129),
        ("C129", &C129, built::C129),
        ("D129", &D129, built::D129),
        ("E129", &E129, built::E129),
        ("F129", &F129, built::F129),
        ("G129", &G129, built::G129),
    ]
}

/// The bytes of `code` (`len` bits) followed by ones, which no code ends in by chance.
fn bytes(len: u8, code: u16) -> [u8; 4] {
    let word = (u32::from(code) << (32 - u32::from(len))) | (u32::MAX >> len);
    word.to_be_bytes()
}

#[test]
fn every_book_is_a_complete_prefix_code() {
    // Kraft's sum of 2^−length is 1 for a code with no gaps; D65 lacks ±31 and ±32, a 13-bit
    // prefix's worth.
    for (name, codes, _) in all() {
        let sum: f64 = codes
            .iter()
            .filter(|c| c.0 > 0)
            .map(|c| 0.5f64.powi(i32::from(c.0)))
            .sum();
        let want = if name == "D65" {
            1.0 - 0.5f64.powi(13)
        } else {
            1.0
        };
        assert_eq!(sum, want, "{name}");
        assert!(
            codes
                .iter()
                .all(|c| c.0 <= 16 && u32::from(c.1) >> c.0 == 0),
            "{name}"
        );
    }
}

#[test]
fn every_code_decodes_to_its_level() {
    let mut codes = 0;
    for (name, table, book) in all() {
        for (i, &(len, code)) in table.iter().enumerate() {
            if len == 0 {
                continue;
            }
            let data = bytes(len, code);
            let mut r = Bits::new(&data);
            assert_eq!(book.index(&mut r).unwrap(), i as u32, "{name} {i}");
            assert_eq!(r.position(), usize::from(len), "{name} {i}");
            codes += 1;
        }
    }
    assert_eq!(codes, 2705);
}

#[test]
fn levels_and_codes_as_printed() {
    // A few rows of D.5, read off the tables: (book, level, length, code).
    let rows: [(Book, i32, u32, u16); 10] = [
        (audio(1, 0).unwrap(), -1, 2, 3),
        (audio(3, 1).unwrap(), -2, 4, 11),
        (audio(7, 0).unwrap(), -10, 11, 1291),
        (audio(7, 0).unwrap(), 12, 14, 10325),
        (audio(9, 3).unwrap(), 30, 15, 28853),
        (audio(10, 3).unwrap(), -37, 11, 1581),
        (audio(10, 3).unwrap(), 37, 11, 1582),
        (scales(0).unwrap(), 23, 13, 1347),
        (scales(0).unwrap(), -64, 14, 15024),
        (scales(4).unwrap(), 0, 0, 0),
    ];
    for (book, level, len, code) in rows {
        if len == 0 {
            continue;
        }
        let data = bytes(len as u8, code);
        assert_eq!(book.signed(&mut Bits::new(&data)).unwrap(), level);
    }
    // A12's `ABITS` 8 is 254 in 8 bits, the eighth level of the book.
    let data = bytes(8, 254);
    assert_eq!(abits(0).unwrap().index(&mut Bits::new(&data)).unwrap(), 7);
    // Transient mode 3 in C4 is 2 in 2 bits.
    let data = bytes(2, 2);
    assert_eq!(tmode(2).unwrap().index(&mut Bits::new(&data)).unwrap(), 3);
}

#[test]
fn books_by_selector() {
    assert!(audio(0, 0).is_none());
    assert!(audio(1, 1).is_none(), "SEL 1 of ABITS 1 is the block code");
    assert!(audio(5, 3).is_none());
    assert!(audio(6, 7).is_none());
    assert!(audio(10, 6).is_some());
    assert!(audio(11, 0).is_none());
    assert!(abits(5).is_none() && scales(5).is_none() && tmode(4).is_none());
}

#[test]
fn a_code_the_book_lacks_is_an_error() {
    // D65's free 13-bit prefix, 1110000101100.
    let data = bytes(13, 0b1110000101100);
    let book = audio(9, 3).unwrap();
    assert!(matches!(
        book.index(&mut Bits::new(&data)),
        Err(Error::Invalid { .. })
    ));
    // A code cut short by the frame's end.
    assert!(matches!(
        audio(10, 3).unwrap().index(&mut Bits::new(&[0b1100_0101])),
        Err(Error::Truncated { .. })
    ));
}
