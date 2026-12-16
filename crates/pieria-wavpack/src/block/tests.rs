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

#[test]
fn the_checksum_four_samples_a_step_is_the_checksum_one_at_a_time() {
    let samples: Vec<i32> = (0..11i32)
        .map(|i| i.wrapping_mul(0x2545_F491).rotate_left(7) ^ i32::MIN)
        .collect();
    for n in 0..=samples.len() {
        let one_at_a_time = samples[..n].iter().fold(u32::MAX, |crc, &s| {
            crc.wrapping_mul(3).wrapping_add(s as u32)
        });
        assert_eq!(checksum(&samples[..n]), one_at_a_time, "{n} samples");
    }
}

#[test]
fn the_checksum_in_lanes_is_the_checksum_one_at_a_time() {
    let samples: Vec<i32> = (0..100i32)
        .map(|i| i.wrapping_mul(0x2545_F491).rotate_left(11) ^ i32::MIN)
        .collect();
    for n in 0..=samples.len() {
        let one_at_a_time = samples[..n].iter().fold(u32::MAX, |crc, &s| {
            crc.wrapping_mul(3).wrapping_add(s as u32)
        });
        assert_eq!(checksum(&samples[..n]), one_at_a_time, "{n} samples");
    }
}

#[test]
fn a_sub_block_0x2c_of_odd_length_is_refused_and_one_of_even_length_read() {
    // wvunpack refuses a sub-block 0x2C of odd length: here a checksum, a window of 0 and a
    // sent bit of 1 for one sample, 5 bytes whose checksum matches, then padded to 6.
    let header = Header {
        flags: 3,
        samples: 1,
        ..int16()
    };
    let setup = |data| Setup {
        int32: Some([1, 0, 0, 0]),
        windowed: Some(data),
        ..Setup::default()
    };
    let crc = u32::MAX.wrapping_mul(9).wrapping_add(7 * 3);
    let mut odd = crc.to_le_bytes().to_vec();
    odd.push(0b10_0000);
    let mut out = [3];
    assert!(finish(&header, &setup(&odd), &mut out).is_err());
    let mut even = odd.clone();
    even.push(0);
    let mut out = [3];
    assert_eq!(finish(&header, &setup(&even), &mut out), Ok(()));
    assert_eq!(out, [7]);
}
