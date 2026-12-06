use super::*;

/// A 16-bit block header without the float flag.
fn int16() -> Header {
    Header {
        size: 0,
        version: 0x410,
        block_index: 0,
        total_samples: None,
        samples: 2,
        flags: 1,
        crc: 0,
    }
}

#[test]
fn float_details_in_an_integer_block_are_refused() {
    // Float details without the header's float flag would rebuild floats into a 16-bit block.
    let setup = Setup {
        float: Some([0, 0, 127, 127]),
        ..Setup::default()
    };
    let mut out = [1, -1];
    assert!(finish(&int16(), &setup, &mut out).is_err());
}

#[test]
fn integer_blocks_wrap_to_their_bit_depth() {
    let mut out = [0x0001_8000, -0x0001_8001];
    assert_eq!(finish(&int16(), &Setup::default(), &mut out), Ok(()));
    assert!(out.iter().all(|&s| (-0x8000..0x8000).contains(&s)));
}

#[test]
fn a_float_block_without_float_details_is_refused() {
    let header = Header {
        flags: 3 | flag::FLOAT,
        ..int16()
    };
    let mut out = [1, -1];
    assert!(finish(&header, &Setup::default(), &mut out).is_err());
}
