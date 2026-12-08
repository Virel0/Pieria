use super::*;
use crate::encoder::writer::Writer;

#[test]
fn quantizes_to_the_nearest_level() {
    // Level q of L stands for (2q − (L − 1))/L.
    for levels in [3u32, 5, 7, 11, 15] {
        for q in 0..levels {
            let value = (2.0 * q as f32 - (levels - 1) as f32) / levels as f32;
            assert_eq!(symmetric(value, levels), q);
            assert_eq!(symmetric(value + 0.4 / levels as f32, levels), q);
        }
        assert_eq!(symmetric(-1.0, levels), 0);
        assert_eq!(symmetric(0.999, levels), levels - 1);
        assert_eq!(symmetric(f32::NAN, levels), 0);
    }
    assert_eq!(asymmetric(0.5, 5), 8);
    assert_eq!(asymmetric(-0.5, 5), 0b11000);
    assert_eq!(asymmetric(0.99, 5), 15);
    assert_eq!(asymmetric(-1.0, 16), 0x8000);
}

#[test]
fn groups_codes_in_their_first_members_place() {
    let mut coefficients = [0f32; BINS];
    let exponents = [0u8; BINS];
    let mut baps = [0u8; BINS];
    // Three of pointer 1 (levels −2/3, 0, 2/3), one of 6 between them, two of 4.
    coefficients[..6].copy_from_slice(&[-0.66, 0.0, 0.5, 0.66, 0.0, 0.0]);
    baps[..6].copy_from_slice(&[1, 1, 6, 1, 4, 4]);
    let mut m = Mantissas::default();
    m.add(&coefficients, &exponents, &baps, (0, 6));
    let mut tally = Tally::default();
    baps[..6].iter().for_each(|&b| tally.add(b));
    let mut w = Writer::default();
    m.write(&mut w);
    assert_eq!(w.bits(), tally.bits());
    assert_eq!(w.bits(), 5 + 5 + 7);
    let bytes = w.finish(24);
    // 9·0 + 3·1 + 2 = 5, then 0.5 in 5 bits (8), then 11·5 + 5 = 60.
    assert_eq!(bytes, [0b0010_1010, 0b0001_1110, 0]);
}

#[test]
fn completes_short_groups() {
    let coefficients = [0f32; BINS];
    let exponents = [0u8; BINS];
    let mut baps = [0u8; BINS];
    baps[..2].copy_from_slice(&[2, 2]);
    let mut m = Mantissas::default();
    m.add(&coefficients, &exponents, &baps, (0, 2));
    let mut w = Writer::default();
    m.write(&mut w);
    // Two codes of the middle level (2) and a zero: 25·2 + 5·2 + 0.
    assert_eq!(w.finish(8), [60 << 1]);
}

#[test]
fn a_tally_holds_the_most_a_block_has() {
    // Seven channels of 256 mantissas each, all of one pointer.
    let alone = [(3, 3), (5, 4), (6, 5), (13, 12), (14, 14), (15, 16)];
    for (bap, bits) in alone {
        let mut tally = Tally::default();
        (0..7 * 256).for_each(|_| tally.add(bap));
        assert_eq!(tally.bits(), 7 * 256 * bits, "{bap}");
    }
    for (bap, bits) in [(1, 5 * 598), (2, 7 * 598), (4, 7 * 896)] {
        let mut tally = Tally::default();
        (0..7 * 256).for_each(|_| tally.add(bap));
        assert_eq!(tally.bits(), bits, "{bap}");
    }
    let mut tally = Tally::default();
    (0..16).for_each(|bap| tally.add(bap));
    assert_eq!(
        tally.bits(),
        3 + 4 + (5..=12).sum::<usize>() + 14 + 16 + 5 + 7 + 7
    );
}
