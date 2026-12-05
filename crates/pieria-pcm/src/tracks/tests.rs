use super::*;

fn int(bytes: u8, big_endian: bool) -> Option<Encoding> {
    Some(Encoding::Signed { bytes, big_endian })
}

fn float(bytes: u8, big_endian: bool) -> Option<Encoding> {
    Some(Encoding::Float { bytes, big_endian })
}

#[test]
fn matroska_codecs() {
    assert_eq!(matroska("A_PCM/INT/LIT", 8), Some(Encoding::Unsigned8));
    assert_eq!(matroska("A_PCM/INT/LIT", 24), int(3, false));
    assert_eq!(matroska("A_PCM/INT/BIG", 32), int(4, true));
    assert_eq!(matroska("A_PCM/FLOAT/IEEE", 32), float(4, false));
    assert_eq!(matroska("A_PCM/FLOAT/IEEE", 64), float(8, false));
    for (codec, depth) in [
        ("A_PCM/INT/LIT", 20),
        ("A_PCM/INT/BIG", 64),
        ("A_PCM/INT/BIG", 8),
        ("A_PCM/FLOAT/IEEE", 16),
        ("A_FLAC", 16),
        ("A_PCM/INT/LIT", u64::MAX),
    ] {
        assert_eq!(matroska(codec, depth), None, "{codec} {depth}");
    }
}

#[test]
fn quicktime_formats() {
    assert_eq!(quicktime(*b"raw ", 8, false), Some(Encoding::Unsigned8));
    assert_eq!(quicktime(*b"twos", 8, false), int(1, true));
    assert_eq!(
        quicktime(*b"twos", 16, true),
        int(2, true),
        "enda is for the in and fl formats"
    );
    assert_eq!(quicktime(*b"sowt", 16, false), int(2, false));
    assert_eq!(quicktime(*b"sowt", 8, false), int(1, false));
    // The in and fl formats' sizes come from the format; versions 0 and 1 often say 16.
    assert_eq!(quicktime(*b"in24", 16, false), int(3, true));
    assert_eq!(quicktime(*b"in24", 16, true), int(3, false));
    assert_eq!(quicktime(*b"in32", 32, true), int(4, false));
    assert_eq!(quicktime(*b"fl32", 16, false), float(4, true));
    assert_eq!(quicktime(*b"fl64", 16, true), float(8, false));
    for (format, size) in [
        (*b"raw ", 16),
        (*b"twos", 12),
        (*b"sowt", 0),
        (*b"lpcm", 16),
        (*b"mp4a", 16),
    ] {
        assert_eq!(quicktime(format, size, false), None, "{format:?} {size}");
    }
}

#[test]
fn blu_ray_packets() {
    // Mono at 48 kHz, 16 bits, stored as two channels: the second is left out.
    let packet = [
        0x00, 0x08, 0x11, 0x40, 0x7F, 0xFF, 0x12, 0x34, 0x80, 0x00, 0x56, 0x78,
    ];
    let mut decoder = BluRayDecoder::new(Limits::default());
    let block = decoder.decode(&packet).unwrap();
    assert_eq!(
        (block.channels, block.sample_rate, block.bits_per_sample),
        (1, 48_000, 16)
    );
    assert_eq!(block.channel(0), Some(&[32767, -32768][..]));
    assert_eq!(block.channel(1), None);
    // Then stereo at 96 kHz, 24 bits: the decoder follows the header.
    let packet = [0x00, 0x06, 0x34, 0xC0, 0x80, 0x00, 0x00, 0x00, 0x00, 0x01];
    let block = decoder.decode(&packet).unwrap();
    assert_eq!(
        (block.channels, block.sample_rate, block.bits_per_sample),
        (2, 96_000, 24)
    );
    assert_eq!(block.samples, [-0x80_0000, 1]);
    // A packet shorter than its header says.
    assert!(matches!(
        decoder.decode(&packet[..9]),
        Err(Error::Truncated { at: 9 })
    ));
    assert!(matches!(
        decoder.decode(&[0, 0, 0x21, 0x40]),
        Err(Error::Unsupported { .. })
    ));
}
