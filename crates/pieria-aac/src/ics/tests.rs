use super::*;
use crate::testing::Writer;

fn rate() -> Rate {
    Rate::new(3).unwrap()
}

/// Reads one channel from what `w` wrote.
fn read(w: &Writer) -> Result<Channel, Error> {
    let data = w.bytes();
    let mut bits = Bits::new(&data);
    let mut ch = Channel::default();
    ch.read(&mut bits, &rate(), None).map(|()| ch)
}

#[test]
fn grouping_bits_join_windows() {
    let mut w = Writer::default();
    w.put(0, 1).put(2, 2).put(0, 1).put(2, 4).put(0b111_0000, 7);
    let data = w.bytes();
    let info = Info::read(&mut Bits::new(&data), &rate()).unwrap();
    assert_eq!(
        (info.group_count, &info.groups[..5]),
        (5, &[4, 1, 1, 1, 1][..])
    );
}

#[test]
fn refusals() {
    // More bands than 48 kHz has (49).
    let mut w = Writer::default();
    w.long(100, 50, 0, 0);
    assert!(matches!(read(&w), Err(Error::Invalid { .. })));
    // The predictor flag: AAC Main.
    let mut w = Writer::default();
    w.put(100, 8).put(0, 4).put(0, 6).put(1, 1);
    assert!(matches!(read(&w), Err(Error::Unsupported { .. })));
    // Book 12.
    let mut w = Writer::default();
    w.long(100, 1, 0, 0).section(12, 1, false);
    assert!(matches!(read(&w), Err(Error::Invalid { .. })));
    // A scale factor past 255.
    let mut w = Writer::default();
    w.long(250, 1, 0, 0)
        .section(1, 1, false)
        .sf(10)
        .put(0, 3)
        .book1([0; 4]);
    assert!(matches!(read(&w), Err(Error::Invalid { .. })));
    // Pulses in short windows.
    let mut w = Writer::default();
    w.put(100, 8)
        .put(0, 1)
        .put(2, 2)
        .put(0, 1)
        .put(0, 4)
        .put(0, 7);
    w.put(1, 1);
    assert!(matches!(read(&w), Err(Error::Invalid { .. })));
}

/// A channel with book 11 over band 0 holding `pair` twice, `extra` bits written after each
/// codeword.
fn book11(pair: [i8; 2], extra: &[(u32, u32)]) -> Writer {
    let &(code, len, _) = tables::BOOK_11.iter().find(|e| e.2 == pair).unwrap();
    let mut w = Writer::default();
    w.long(200, 1, 0, 0).section(11, 1, false).sf(0).put(0, 3);
    for _ in 0..2 {
        w.code(code, len);
        for &(v, n) in extra {
            w.put(v, n);
        }
    }
    w
}

#[test]
fn escapes_and_signs() {
    // (16, 3): signs (first negative, second positive), then the escape: 2 ones, a zero and 6
    // bits, 2^6 + 5.
    let ch = read(&book11([16, 3], &[(0b10, 2), (0b110, 3), (5, 6)])).unwrap();
    assert_eq!(&ch.quantized[..4], &[-69, 3, -69, 3]);
    // Nine ones is past 8191.
    let w = book11([16, 0], &[(0, 1), (0x1FF, 9), (0, 14)]);
    assert!(matches!(read(&w), Err(Error::Invalid { .. })));
}

#[test]
fn pulses_move_values_away_from_zero() {
    // Band 5 (lines 20 to 23 at 48 kHz) holds (1, -1, 0, 1); pulses at 20 (+1), 21 (+2) and
    // 22 (+3): a zero goes negative.
    let mut w = Writer::default();
    w.long(200, 6, 0, 0)
        .section(0, 5, false)
        .section(1, 1, false)
        .sf(0);
    w.put(1, 1)
        .put(2, 2)
        .put(5, 6)
        .put(0, 5)
        .put(1, 4)
        .put(1, 5)
        .put(2, 4)
        .put(1, 5)
        .put(3, 4);
    w.put(0, 2).book1([1, -1, 0, 1]);
    let ch = read(&w).unwrap();
    assert_eq!(&ch.quantized[20..24], &[2, -3, -3, 1]);
}

/// A band read as it was before codewords carried their values: the symbol, then its values
/// looked up, then the signs read one value at a time from a field read together.
fn read_band_before(bits: &mut Bits<'_>, book: u8, lines: &mut [i32]) -> Result<(), Error> {
    let (huffman, values) = &books().spectral[usize::from(book) - 1];
    let dim = if book <= 4 { 4 } else { 2 };
    let unsigned = !matches!(book, 1 | 2 | 5 | 6);
    for chunk in lines.chunks_mut(dim) {
        let v = values[huffman.read(bits)?];
        let mut signs = 0;
        let mut left = 0;
        if unsigned {
            left = v.iter().filter(|&&x| x != 0).count() as u32;
            signs = bits.read(left)?;
        }
        for (out, &x) in chunk.iter_mut().zip(&v) {
            let mut q = i32::from(x);
            if unsigned && q != 0 {
                left -= 1;
                if signs >> left & 1 == 1 {
                    q = -q;
                }
            }
            *out = q;
        }
        if book == 11 {
            for out in chunk.iter_mut() {
                if out.abs() == 16 {
                    *out = out.signum() * escape(bits)?;
                }
            }
        }
    }
    Ok(())
}

#[test]
fn bands_read_as_they_did_before() {
    // Valid codewords of every book with random signs and escapes, then random bytes, read
    // as bands of every width a rate has, from every bit of the first byte: the same lines,
    // the same errors and the same position after.
    let mut state = 0x9e37_79b9u32;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    for book in 1..=11u8 {
        let mut w = Writer::default();
        w.put(next(), 7);
        for _ in 0..200 {
            let codes: Vec<(u32, u8)> = match book {
                1 => tables::BOOK_1.iter().map(|e| (e.0, e.1)).collect(),
                2 => tables::BOOK_2.iter().map(|e| (e.0, e.1)).collect(),
                3 => tables::BOOK_3.iter().map(|e| (e.0, e.1)).collect(),
                4 => tables::BOOK_4.iter().map(|e| (e.0, e.1)).collect(),
                5 => tables::BOOK_5.iter().map(|e| (e.0, e.1)).collect(),
                6 => tables::BOOK_6.iter().map(|e| (e.0, e.1)).collect(),
                7 => tables::BOOK_7.iter().map(|e| (e.0, e.1)).collect(),
                8 => tables::BOOK_8.iter().map(|e| (e.0, e.1)).collect(),
                9 => tables::BOOK_9.iter().map(|e| (e.0, e.1)).collect(),
                10 => tables::BOOK_10.iter().map(|e| (e.0, e.1)).collect(),
                _ => tables::BOOK_11.iter().map(|e| (e.0, e.1)).collect(),
            };
            let (code, len) = codes[next() as usize % codes.len()];
            w.code(code, len);
            // Sign bits and escapes take random bits: some read as escapes, some not.
            w.put(next(), next() % 13);
        }
        let mut data = w.bytes();
        data.extend((0..64).map(|_| next() as u8));
        for start in 0..8 {
            for width in [4, 8, 12, 16, 32, 96, 1024] {
                let (mut got, mut want) = (vec![0i32; width], vec![0i32; width]);
                let (mut a, mut b) = (Bits::new(&data), Bits::new(&data));
                a.skip(start).unwrap();
                b.skip(start).unwrap();
                let r = read_band(&mut a, book, &mut got);
                let s = read_band_before(&mut b, book, &mut want);
                assert_eq!(
                    format!("{r:?}"),
                    format!("{s:?}"),
                    "book {book} width {width}"
                );
                if r.is_ok() {
                    assert_eq!(got, want, "book {book} width {width}");
                    assert_eq!(a.left(), b.left(), "book {book} width {width}");
                }
            }
        }
    }
}
