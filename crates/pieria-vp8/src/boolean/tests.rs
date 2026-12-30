use super::*;
use crate::craft::{Rng, Taste, Writer};

/// Some bits written with each probability, and those probabilities.
fn written() -> (Vec<u8>, Vec<(u8, bool)>) {
    let mut rng = Rng::new(9);
    let mut writer = Writer::new(Rng::new(1), Taste::default());
    let bits: Vec<_> = (0..2000)
        .map(|_| (rng.below(256) as u8, rng.percent(50)))
        .collect();
    for &(p, bit) in &bits {
        writer.put(p.max(1), bit);
    }
    (writer.finish(), bits)
}

#[test]
fn a_decoder_goes_on_where_another_was() {
    let (data, bits) = written();
    let mut first = BoolDecoder::new(&data);
    for (i, &(p, bit)) in bits.iter().enumerate() {
        let mark = first.mark(&data);
        let mut second = BoolDecoder::resume(&data, &mark);
        assert_eq!(first.read(p.max(1)), bit);
        for &(p, bit) in bits.iter().skip(i).take(40) {
            assert_eq!(second.read(p.max(1)), bit);
        }
    }
}

#[test]
fn past_the_end_of_the_data_the_bits_are_zeros_and_that_is_known() {
    let mut padded = vec![0xA5, 0x3C, 0x77];
    let short = padded.clone();
    padded.extend([0; 64]);
    let (mut cut, mut whole) = (BoolDecoder::new(&short), BoolDecoder::new(&padded));
    for i in 0..300 {
        let p = (i % 255 + 1) as u8;
        assert_eq!(cut.read(p), whole.read(p), "bit {i}");
    }
    assert!(cut.overrun() && !whole.overrun());
    // However long it goes on.
    let mut none = BoolDecoder::new(&[]);
    for _ in 0..5_000_000 {
        assert!(!none.read(128));
    }
    assert!(none.overrun());
}

#[test]
fn numbers_and_trees_are_read_as_written() {
    let mut writer = Writer::new(Rng::new(1), Taste::default());
    writer.put_literal(7, 0x55);
    writer.put_optional(6, Some(-33));
    writer.put_optional(6, None);
    // The third leaf of a tree of three.
    writer.put(200, true);
    writer.put(10, true);
    let data = writer.finish();
    let mut bits = BoolDecoder::new(&data);
    assert_eq!(bits.literal(7), 0x55);
    assert!(bits.flag());
    assert_eq!(bits.signed(6), -33);
    assert!(!bits.flag());
    assert_eq!(bits.tree(&[0, 2, -1, -2], &[200, 10]), 2);
}
