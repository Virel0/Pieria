use super::*;
use crate::bits::Bits;
use crate::testing;

/// Bytes written by `f`, aligned.
fn written(f: impl FnOnce(&mut BitWriter)) -> Vec<u8> {
    let mut w = BitWriter::default();
    f(&mut w);
    w.align();
    w.bytes().to_vec()
}

#[test]
fn bits_go_out_most_significant_first() {
    let bytes = written(|w| {
        w.put(0b101, 3);
        w.put(0x1F, 5);
        w.put(0xABCD, 16);
        w.put(0, 0);
        w.put(1, 1);
    });
    assert_eq!(bytes, [0b1011_1111, 0xAB, 0xCD, 0x80]);
}

#[test]
fn values_wider_than_asked_are_cut_to_their_low_bits() {
    assert_eq!(written(|w| w.put(0x00FF_FFFF_FFFF, 4)), [0xF0]);
    assert_eq!(written(|w| w.put_signed(-1, 3)), [0b1110_0000]);
    assert_eq!(written(|w| w.put_signed(-2, 32)), [0xFF, 0xFF, 0xFF, 0xFE]);
}

#[test]
fn every_width_and_offset_matches_the_bit_at_a_time_writer() {
    let mut w = BitWriter::default();
    let mut slow = testing::BitWriter::new();
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    for i in 0..2000u32 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let n = i % 33;
        w.put(x, n);
        slow.put(x, n);
    }
    let bits = w.len_bits();
    w.align();
    slow.align();
    assert_eq!(bits, (0..2000u64).map(|i| i % 33).sum::<u64>());
    assert_eq!(w.bytes(), slow.bytes());
}

#[test]
fn rice_codes_read_back() {
    for k in [0, 1, 5, 14, 20, 30] {
        // Codes of up to a few thousand bits, and the largest residuals with large parameters.
        let extremes = if k >= 20 {
            [i32::MAX, -i32::MAX]
        } else {
            [1 << 12, -(1 << 12)]
        };
        let residuals: Vec<i32> = (-300..300)
            .map(|v| (v * v * v) >> 12)
            .chain(extremes)
            .chain([0, 1, -1])
            .collect();
        let bytes = written(|w| {
            w.put(0b11, 2);
            w.rice(&residuals, k);
            w.unary(40);
        });
        let mut r = Bits::new(&bytes);
        assert_eq!(r.read(2).unwrap(), 0b11);
        let mut back = vec![0i32; residuals.len()];
        r.read_rice(k, &mut back, |v| v as i32).unwrap();
        assert_eq!(back, residuals, "k = {k}");
        assert_eq!(r.read_unary(64).unwrap(), 40);
    }
}

#[test]
fn whole_bytes_follow_bits_after_alignment() {
    let bytes = written(|w| {
        w.put(1, 1);
        w.bytes_out(&[0x12, 0x34]);
        w.zeros(70);
        w.put(1, 1);
    });
    assert_eq!(&bytes[..3], [0x80, 0x12, 0x34]);
    assert_eq!(&bytes[3..], [0, 0, 0, 0, 0, 0, 0, 0, 0b0000_0010]);
}

#[test]
fn clearing_keeps_nothing() {
    let mut w = BitWriter::default();
    w.put(0x3FF, 10);
    w.clear();
    w.put(0b1, 1);
    w.align();
    assert_eq!(w.bytes(), [0x80]);
}
