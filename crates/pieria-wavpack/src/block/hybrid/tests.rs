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
