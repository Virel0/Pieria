#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::craft::Bits;

fn restart(dither: bool) -> Restart {
    Restart {
        dither,
        min_channel: 0,
        max_channel: 1,
        max_matrix_channel: 1,
        dither_shift: 0,
        seed: 0,
        lossless_check: 0,
        assignment: [0; MAX_CHANNELS],
    }
}

fn read_bits(bits: &str, dither: bool) -> Result<Matrices, Error> {
    let mut b = Bits::default();
    b.text(bits);
    let data = b.bytes();
    read(&mut BitReader::new(&data), &restart(dither))
}

#[test]
fn reads_both_forms() {
    // With dither: two channels and two dither inputs, no noise shift. A matrix of channel 1,
    // 2 fractional bits, bypassed bits: −0.75 · ch0, nothing of ch1, 1 · dither B.
    let m = read_bits("0001  0001 0010 1  1 1101 0 0 1 0100", true).unwrap();
    assert_eq!(m.count, 1);
    let first = m.list[0];
    assert_eq!(
        (first.channel, first.bypass, first.noise_shift),
        (1, true, 0)
    );
    assert_eq!(&first.coefs[..4], &[-3 << 12, 0, 0, 1 << 14]);
    // With noise: two channels, then a 4-bit noise shift.
    let m = read_bits(
        "0010  0000 0000 0 1 01 0 1001  0001 1110 0 0 1 0111111111111111 0000",
        false,
    )
    .unwrap();
    assert_eq!(m.used().len(), 2);
    assert_eq!((m.list[0].coefs[0], m.list[0].noise_shift), (1 << 14, 9));
    assert_eq!(m.list[1].coefs[..2], [0, (1 << 15) - 1]);
}

#[test]
fn refuses_a_channel_out_of_range_and_more_than_14_fractional_bits() {
    assert!(read_bits("0001  0010 0000 0 0 0 0 0", true).is_err());
    assert!(read_bits("0001  0000 1111 0 0 0 0 0", true).is_err());
}
