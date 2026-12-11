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

#[test]
fn a_negative_output_shift_changes_no_shift() {
    use crate::params::{Params, States};
    use crate::restart::Restart;
    let restart = Restart {
        dither: true,
        min_channel: 0,
        max_channel: 1,
        max_matrix_channel: 1,
        dither_shift: 0,
        seed: 0,
        lossless_check: 0,
        assignment: [0; 16],
    };
    let mut params = Params::default();
    params.output_shift[0] = 3;
    // New presence bits none, no block size, no matrices, output shifts 2 and −1.
    let mut b = Bits::default();
    b.flag(false)
        .flag(false)
        .flag(false)
        .flag(true)
        .put(2, 4)
        .put(-1, 4);
    b.flag(false).flag(false).flag(false);
    let mut states: States = [None; 16];
    assert!(
        params
            .read(&b.words(), 0, &restart, 40, &mut states)
            .is_err()
    );
    assert_eq!(params.output_shift[..2], [3, 0]);
}
