#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::craft::Bits;

fn restart() -> Restart {
    Restart {
        dither: true,
        min_channel: 0,
        max_channel: 1,
        max_matrix_channel: 1,
        dither_shift: 0,
        seed: 0,
        lossless_check: 0,
        assignment: [0; MAX_CHANNELS],
    }
}

/// Reads a block header from `bits` into `params`, and says how many bits it took.
fn header(bits: &str, params: &mut Params) -> Result<u64, Error> {
    let mut b = Bits::default();
    b.text(bits);
    let data = b.bytes();
    let mut r = BitReader::new(&data);
    let mut history = [History::default(); MAX_CHANNELS];
    read_header(&mut r, &restart(), params, &mut history, 40)?;
    Ok(r.position())
}

#[test]
fn presence_bits_say_which_fields_a_header_reads() {
    let mut params = Params::default();
    // New presence bits: block size and quantisation steps only, from this header on.
    let bits = "1 10010000  1 000010000  1 0011 0001  0 0";
    assert_eq!(header(bits, &mut params).unwrap(), 30);
    assert_eq!(params.presence, 0x90);
    assert_eq!(params.block_size, 16);
    assert_eq!(&params.quant[..2], &[3, 1]);
    // Now a header is the block size's and steps' flags, then the channels' flags.
    assert_eq!(header("0 0  0 0", &mut params).unwrap(), 4);
}

#[test]
fn refuses_blocks_of_fewer_than_8_samples_or_more_than_a_unit() {
    for size in ["000000111", "000101001"] {
        let mut params = Params::default();
        let bits = format!("0 1 {size} 0 0 0  0 0");
        assert!(matches!(
            header(&bits, &mut params),
            Err(Error::Invalid { .. })
        ));
    }
}

#[test]
fn a_residual_is_its_code_and_bits_centred_offset_and_stepped() {
    let channel = Channel {
        book: 1,
        lsbs: 4,
        offset: 3,
        ..Channel::default()
    };
    // Book 1's −3 is 001; then 4 − 1 bits of 5; at a step of 2: ((−3 · 8 + 5) + 3) · 2.
    let coding = Coding::new(&channel, 1);
    let mut b = Bits::default();
    b.text("001 101");
    let data = b.bytes();
    let mut bits = crate::bits::Bits::new(&data, 0);
    assert_eq!(coding.residual(&mut bits).unwrap(), -32);
    assert_eq!(bits.position(), 6);
    // No codebook: the bits less half their range.
    let plain = Coding::new(&Channel::default(), 0);
    let mut b = Bits::default();
    b.put(5, 24);
    let data = b.bytes();
    assert_eq!(
        plain
            .residual(&mut crate::bits::Bits::new(&data, 0))
            .unwrap(),
        5 - (1 << 23)
    );
}
