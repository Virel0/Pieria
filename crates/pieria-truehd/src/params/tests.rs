//! The presence bits, as crafted streams showed them: with each bit cleared, the one field it
//! gates is left out and the rest of the header still reads.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use crate::craft::{self, Bits, RestartFields};

/// A block header that sets new presence bits `presence`, then carries every field they allow:
/// 8 samples, no matrices, shifts or steps (all flags clear), and for both channels no filters,
/// an offset of 3, no codebook and 8 bits.
fn header(presence: i64) -> Bits {
    let mut b = Bits::default();
    b.flag(true).put(presence, 8);
    if presence & 0x80 != 0 {
        b.flag(true).put(8, 9);
    }
    for bit in [0x40, 0x20, 0x10] {
        if presence & bit != 0 {
            b.flag(false);
        }
    }
    for _ in 0..2 {
        b.flag(true);
        for bit in [0x08, 0x04] {
            if presence & bit != 0 {
                b.flag(false);
            }
        }
        if presence & 0x02 != 0 {
            b.flag(true).put(3, 15);
        }
        b.put(0, 2).put(8, 5);
    }
    b
}

#[test]
fn each_presence_bit_gates_one_field() {
    for presence in [0xFF, 0x7F, 0xBF, 0xDF, 0xEF, 0xF7, 0xFB, 0xFD, 0xFE, 0x00] {
        let data = craft::codes(&[7; 16], 8);
        let mut seg = craft::restart(&RestartFields::default());
        seg.append(&header(presence)).append(&data).flag(true);
        let out = craft::decode(&[craft::unit(&seg, true)]).unwrap();
        let expected = if presence & 0x02 != 0 { 10 } else { 7 };
        assert_eq!(out[0], [expected; 8], "{presence:#x}");
    }
}
