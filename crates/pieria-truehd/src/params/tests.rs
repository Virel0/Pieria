#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::craft::Bits;

/// Reads a channel's parameters from `bits`, every field allowed, onto the defaults.
fn read(bits: &str) -> Result<(Channel, History), Error> {
    let mut b = Bits::default();
    b.text(bits);
    let data = b.bytes();
    let mut r = BitReader::new(&data);
    let (mut channel, mut history) = (Channel::default(), History::default());
    read_channel(&mut r, 0xFF, &mut channel, &mut history)?;
    Ok((channel, history))
}

#[test]
fn signed_fields() {
    assert_eq!(signed(0b0111, 4), 7);
    assert_eq!(signed(0b1000, 4), -8);
    assert_eq!(signed(0b1, 1), -1);
    assert_eq!(signed(0, 0), 0);
}

#[test]
fn reads_filters_a_state_an_offset_a_codebook_and_lsbs() {
    // FIR: order 2, shift 5, 3-bit coefficients 3 and −4 shifted up by 2, no state. IIR:
    // order 1, shift 5, coefficient −1, a 4-bit state of −3 shifted up by 1. Offset −2, book 1,
    // 9 LSBs.
    let (channel, history) = read(
        "1 0010 0101 00011 010 011 100 0  1 0001 0101 00011 000 111 1 0100 0001 1101  \
         1 111111111111110  01 01001",
    )
    .unwrap();
    assert_eq!(
        channel.fir,
        Filter {
            order: 2,
            shift: 5,
            coefs: [12, -16, 0, 0, 0, 0, 0, 0]
        }
    );
    assert_eq!((channel.iir.order, channel.iir.coefs[0]), (1, -1));
    assert_eq!(history.inputs[0], -6);
    assert_eq!((channel.offset, channel.book, channel.lsbs), (-2, 1, 9));
}

#[test]
fn refuses_what_ffmpeg_refuses_and_lsbs_never_observed() {
    let invalid = [
        "1 0001 0000 00001 000 1 1",             // an FIR filter with a state
        "1 1001",                                // FIR order 9
        "0 1 0101",                              // IIR order 5
        "1 0001 0000 00000 000",                 // coefficients of no bits
        "1 0001 0000 01111 010 000000000000000", // 15 bits shifted up by 2
        "1 0001 0001 00010 000 01 0  1 0001 0010 00010 000 01 0", // different shifts
        "1 0101 0000 00010 000 01 01 01 01 01 0  1 0100 0000 00010 000 01 01 01 01 0", // 9 taps
    ];
    for bits in invalid {
        assert!(matches!(read(bits), Err(Error::Invalid { .. })), "{bits}");
    }
    // More than 24 LSBs, never observed, is refused like damage: it comes from a block header,
    // which may be one that damage passing the segment's checks left.
    assert!(matches!(read("0 0 0 00 11001"), Err(Error::Invalid { .. })));
}
