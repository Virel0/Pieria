use super::*;
use crate::header::{Stereo, parse_header};

fn header(block_size: u32, sample_rate: u32, bits: u8, number: u32) -> Header {
    Header {
        block_size,
        sample_rate,
        channel_code: 1,
        bits_per_sample: bits,
        number,
    }
}

fn written(h: &Header) -> Vec<u8> {
    let mut out = [0u8; MAX_LEN];
    let len = write(h, &mut out);
    out[..len].to_vec()
}

#[test]
fn frame_numbers_are_coded_like_utf8() {
    // RFC 9639, 9.1.5: as UTF-8 codes the same values.
    let cases: [(u32, &[u8]); 8] = [
        (0, &[0x00]),
        (0x7F, &[0x7F]),
        (0x80, &[0xC2, 0x80]),
        (0x7FF, &[0xDF, 0xBF]),
        (0x800, &[0xE0, 0xA0, 0x80]),
        (0xFFFF, &[0xEF, 0xBF, 0xBF]),
        (0x1_0000, &[0xF0, 0x90, 0x80, 0x80]),
        (0x7FFF_FFFF, &[0xFD, 0xBF, 0xBF, 0xBF, 0xBF, 0xBF]),
    ];
    for (number, coded) in cases {
        let (bytes, len) = coded_number(number);
        assert_eq!(&bytes[..len], coded, "{number:#x}");
        if let Some(c) = char::from_u32(number) {
            let mut utf8 = [0u8; 4];
            assert_eq!(c.encode_utf8(&mut utf8).as_bytes(), coded);
        }
    }
}

#[test]
fn the_decoder_reads_back_every_field() {
    let sizes = [
        1, 16, 192, 193, 256, 257, 576, 1000, 1152, 2304, 4096, 4608, 8192, 16384, 32768, 65535,
    ];
    let rates = [
        1, 8000, 11025, 12000, 16000, 22050, 24000, 32000, 37800, 44100, 48000, 88200, 96000,
        100_000, 176_400, 192_000, 255_000, 700_001,
    ];
    for size in sizes {
        for rate in rates {
            for bits in [4, 16, 24, 32] {
                for number in [0, 128, 0x7FFF_FFFF] {
                    let bytes = written(&header(size, rate, bits, number));
                    let h = parse_header(&bytes).unwrap();
                    assert_eq!(h.len, bytes.len());
                    assert!(!h.variable);
                    assert_eq!(h.block_size, size);
                    assert_eq!(h.number, u64::from(number));
                    assert_eq!(h.stereo, Stereo::Independent(2));
                    // Rates and depths without a code are left to STREAMINFO.
                    assert!(h.sample_rate.is_none_or(|r| r == rate));
                    assert!(h.bits_per_sample.is_none_or(|b| b == bits));
                    assert_eq!(h.sample_rate.is_none(), rate == 700_001);
                    assert_eq!(h.bits_per_sample.is_none(), bits == 4);
                }
            }
        }
    }
}

#[test]
fn common_sizes_and_rates_take_no_extra_bytes() {
    // Sync, codes, a one-byte frame number and the CRC.
    assert_eq!(written(&header(4096, 44_100, 16, 5)).len(), 6);
    assert_eq!(written(&header(1152, 48_000, 24, 5)).len(), 6);
    // An uncommon size in 8 or 16 bits, a rate in kHz, Hz or tens of Hz.
    assert_eq!(written(&header(100, 44_100, 16, 5)).len(), 7);
    assert_eq!(written(&header(1000, 44_100, 16, 5)).len(), 8);
    assert_eq!(written(&header(4096, 12_000, 16, 5)).len(), 7);
    assert_eq!(written(&header(4096, 37_800, 16, 5)).len(), 8);
    assert_eq!(written(&header(4096, 100_010, 16, 5)).len(), 8);
}

#[test]
fn the_channel_code_and_sync_are_where_the_rfc_puts_them() {
    let mut h = header(4096, 44_100, 16, 0);
    h.channel_code = 10;
    let bytes = written(&h);
    assert_eq!(bytes[..4], [0xFF, 0xF8, 0xC9, 0xA8]);
    assert_eq!(parse_header(&bytes).unwrap().stereo, Stereo::MidSide);
}
