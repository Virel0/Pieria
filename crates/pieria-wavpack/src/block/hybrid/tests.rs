use super::*;

/// A 32-bit hybrid block's header.
fn int32() -> Header {
    Header {
        size: 0,
        version: 0x410,
        block_index: 0,
        total_samples: None,
        samples: 1,
        flags: 3 | flag::HYBRID,
        crc: 0,
    }
}

#[test]
fn lossy_32_bit_samples_without_sent_bits_keep_their_low_8_bits_clear_of_ones() {
    // What wvunpack -i made of crafted one-sample blocks: the residual, the 32-bit integer
    // details (no bits sent, then zeros, ones or duplicates), and the sample.
    let cases = [
        (5, [0, 0, 4, 0], 0x50),
        (5, [0, 0, 12, 0], 0x5F00),
        (0, [0, 0, 16, 0], 0xFF00),
        (0, [0, 0, 31, 0], 0x7FFF_FF00),
        (0, [0, 0, 32, 0], 0),
        (6, [0, 0, 9, 0], 0xD00),
        (1, [0, 0, 0, 9], 0x300),
        (3, [0, 0, 0, 16], 0x3FF00),
        (5, [0, 0, 0, 12], 0x5F00),
        (-1, [0, 0, 4, 0], -0x10),
        (-2, [0, 0, 12, 0], -0x1100),
        (-6, [0, 0, 0, 12], -0x6000),
        (-1, [0, 12, 0, 0], -0x1000),
        // With bits sent but not at hand, ones and duplicates are zeros, as before.
        (5, [4, 0, 12, 0], 0x50000),
        (-1, [1, 0, 0, 12], -0x2000),
    ];
    for (value, int32_info, expected) in cases {
        let mut out = [value];
        assert_eq!(
            finish_ints(&int32(), Some(int32_info), None, false, &mut out),
            Ok(())
        );
        assert_eq!(out, [expected], "{value} with {int32_info:?}");
    }
}

#[test]
fn the_header_shift_comes_after_the_bits_shifted_in() {
    // What wvunpack -i made of crafted one-sample blocks with a header shift: the residual,
    // the 32-bit integer details, the shift, and the sample, in 32-bit blocks and a 16-bit one.
    let cases = [
        (3, 1, [0, 0, 8, 0], 8, 0x1FF00),
        (3, 5, [0, 0, 0, 9], 1, 0x1700),
        (3, 1, [0, 0, 4, 0], 4, 0x100),
        (3, 3, [0, 0, 0, 2], 3, 0x60),
        (3, -2, [0, 0, 4, 0], 4, -0x200),
        (3, 0, [0, 0, 31, 0], 1, 0x7FFF_FF00),
        (3, 1, [0, 0, 20, 0], 12, 0x7FFF_F000),
        (3, 0x123, [0, 0, 0, 0], 24, 0x7F00_0000),
        (1, 1, [0, 0, 4, 0], 4, 0x1F0),
        (1, 0x1000, [0, 0, 0, 0], 4, 0x7FF0),
        (1, -0x1001, [0, 0, 0, 0], 4, -0x8000),
    ];
    for (bytes, value, int32_info, shift, expected) in cases {
        let header = Header {
            flags: bytes | flag::HYBRID | shift << 13,
            ..int32()
        };
        let mut out = [value];
        let setup = Setup {
            int32: Some(int32_info),
            ..Setup::default()
        };
        assert_eq!(
            finish(&header, &setup, (None, None), false, &mut out),
            Ok(())
        );
        assert_eq!(
            out,
            [expected],
            "{value} with {int32_info:?} and a shift of {shift}"
        );
    }
}

#[test]
fn a_header_shift_as_large_as_the_samples_bits_gives_0() {
    // What wvunpack -i made of crafted one-sample blocks with 32-bit integer details shifting
    // nothing in: the bytes per sample less one, the residual, the shift, and the sample. Up
    // to a shift one short of the bits the sample stops at its ends shifted down; from there
    // on it is 0, where shifting -1 would leave the sample's range.
    let cases = [
        (0, -1, 7, -0x80),
        (0, 1, 7, 0),
        (0, -1, 8, 0),
        (0, 5, 9, 0),
        (0, -0x41, 31, 0),
        (1, -1, 15, -0x8000),
        (1, 5, 15, 0),
        (1, -1, 16, 0),
        (1, -3, 17, 0),
        (1, 0x40, 24, 0),
        (1, -0x41, 31, 0),
        (2, -1, 20, -0x10_0000),
        (2, 5, 20, 0x50_0000),
        (2, 0x40, 20, 0x70_0000),
        (2, -0x41, 20, -0x80_0000),
        (2, -1, 23, -0x80_0000),
        (2, -1, 24, 0),
        (2, 1, 31, 0),
    ];
    for (bytes, value, shift, expected) in cases {
        let header = Header {
            flags: bytes | flag::HYBRID | shift << 13,
            ..int32()
        };
        let setup = Setup {
            int32: Some([0; 4]),
            ..Setup::default()
        };
        let mut out = [value];
        assert_eq!(
            finish(&header, &setup, (None, None), false, &mut out),
            Ok(())
        );
        assert_eq!(
            out,
            [expected],
            "{value} in {bytes} bytes with a shift of {shift}"
        );
    }
}

#[test]
fn sent_bits_with_a_correction_but_no_extra_bitstream_are_refused() {
    // Without its correction a block's missing sent bits are zeros; with it they are refused,
    // never left out unchecked.
    let mut out = [5];
    assert_eq!(
        finish_ints(&int32(), Some([8, 0, 0, 0]), None, false, &mut out),
        Ok(())
    );
    assert_eq!(out, [0x500]);
    let mut out = [5];
    assert!(finish_ints(&int32(), Some([8, 0, 0, 0]), None, true, &mut out).is_err());
}
