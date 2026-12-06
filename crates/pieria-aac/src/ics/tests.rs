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
