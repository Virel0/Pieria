use super::*;

/// A WAV header with a `LIST` chunk of an odd length before its `fmt ` chunk.
fn wav(format: u16, mask: u32) -> Vec<u8> {
    let mut wav = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt \x28\0\0\0".to_vec();
    wav.extend(format.to_le_bytes());
    wav.extend([0; 18]);
    wav.extend(mask.to_le_bytes());
    wav.extend([0; 16]);
    wav
}

#[test]
fn the_mask_is_the_stored_wav_headers() {
    assert_eq!(mask(&wav(0xFFFE, 0x60F)), 0x60F);
    assert_eq!(mask(&wav(1, 0x60F)), 0);
    assert_eq!(mask(&wav(0xFFFE, 0x60F)[..40]), 0);
    assert_eq!(mask(b"FORM\0\0\0\0AIFFfmt "), 0);
    assert_eq!(mask(b""), 0);
}

#[test]
fn old_headers_have_optional_fields_before_what_they_store() {
    // Version 3.95, extra high, 24 bits, with a peak and a seek table's length.
    let mut data = b"MAC ".to_vec();
    for short in [3950u16, 4000, 8 | 4 | 16, 2] {
        data.extend(short.to_le_bytes());
    }
    for long in [48_000u32, 44, 7, 3, 1000, 0x7FFF, 5] {
        data.extend(long.to_le_bytes());
    }
    let header = Header::parse(&data, 0).unwrap();
    assert_eq!((header.info.bits_per_sample, header.info.frames), (24, 3));
    assert_eq!(header.info.level, Level::ExtraHigh);
    assert_eq!(header.info.samples(), 2 * 294_912 + 1000);
    assert_eq!((header.stored_at, header.stored), (40, 44));
    assert_eq!((header.seek_at, header.seek_elements), (84, 5));
    // Without them, and with a plain WAV header that isn't stored.
    data[8] = 32;
    let header = Header::parse(&data, 0).unwrap();
    assert_eq!((header.info.bits_per_sample, header.stored), (16, 0));
    assert_eq!((header.seek_at, header.seek_elements), (32, 3));
    assert!(Header::parse(&data[..31], 0).is_err());
}
