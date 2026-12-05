use super::*;

/// A slow, obviously right reader to compare with: one bit at a time.
fn bit(data: &[u8], pos: usize) -> u64 {
    u64::from((data[pos / 8] >> (7 - pos % 8)) & 1)
}

fn slow(data: &[u8], pos: usize, n: usize) -> u64 {
    (pos..pos + n).fold(0, |v, p| (v << 1) | bit(data, p))
}

#[test]
fn reads_fields_of_every_width_across_refills() {
    let data: Vec<u8> = (0..200u32)
        .map(|i| (i * 37 + (i >> 3) * 11) as u8)
        .collect();
    for start_width in 0..=MAX_READ {
        let mut r = Bits::new(&data);
        let mut pos = 0usize;
        let mut width = start_width;
        while pos + width as usize <= data.len() * 8 {
            let want = slow(&data, pos, width as usize);
            assert_eq!(r.read(width).unwrap(), want, "{width} bits at {pos}");
            pos += width as usize;
            assert_eq!(r.bytes_read(), pos.div_ceil(8));
            width = (width * 7 + 3) % (MAX_READ + 1);
        }
    }
}

#[test]
fn signed_fields_extend_their_sign() {
    let mut r = Bits::new(&[0b1110_0110, 0b0000_0000]);
    assert_eq!(r.read_signed(3).unwrap(), -1);
    assert_eq!(r.read_signed(3).unwrap(), 1);
    assert_eq!(r.read_signed(0).unwrap(), 0);
    assert_eq!(r.read_signed(3).unwrap(), -4);
    // 33 bits: a side channel's sample of 32-bit audio, here −2^32 + 1.
    let mut r = Bits::new(&[0x80, 0x00, 0x00, 0x00, 0x80]);
    assert_eq!(r.read_signed(33).unwrap(), -(1i64 << 32) + 1);
}

#[test]
fn unary_numbers_short_and_across_refills() {
    // 0, 1, 7, then 70 zeros and a one, then 3.
    let mut bits = String::from("1" /* 0 */);
    bits.push_str("01");
    bits.push_str("00000001");
    bits.push_str(&"0".repeat(70));
    bits.push('1');
    bits.push_str("0001");
    while bits.len() % 8 != 0 {
        bits.push('0');
    }
    let data: Vec<u8> = bits
        .as_bytes()
        .chunks(8)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 2).unwrap())
        .collect();
    let mut r = Bits::new(&data);
    for want in [0, 1, 7, 70, 3] {
        assert_eq!(r.read_unary(u64::MAX).unwrap(), want);
    }
}

#[test]
fn a_unary_number_past_its_limit_or_the_data_is_an_error() {
    let zeros = [0u8; 40];
    assert!(matches!(
        Bits::new(&zeros).read_unary(100),
        Err(Error::Invalid { .. })
    ));
    assert_eq!(
        Bits::new(&zeros).read_unary(u64::MAX),
        Err(Error::Truncated { at: 40 })
    );
}

#[test]
fn reading_past_the_end_is_truncated_and_too_wide_is_invalid() {
    let mut r = Bits::new(&[0xAB, 0xCD]);
    assert_eq!(r.read(12).unwrap(), 0xABC);
    assert_eq!(r.read(5), Err(Error::Truncated { at: 2 }));
    assert_eq!(r.read(4).unwrap(), 0xD);
    assert!(matches!(
        Bits::new(&[0; 16]).read(57),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn aligning_skips_to_the_next_byte() {
    let mut r = Bits::new(&[0xFF, 0x12, 0x34]);
    r.read(3).unwrap();
    r.align();
    assert_eq!(r.bytes_read(), 1);
    assert_eq!(r.read(8).unwrap(), 0x12);
    r.align();
    assert_eq!(r.read(8).unwrap(), 0x34);
}
