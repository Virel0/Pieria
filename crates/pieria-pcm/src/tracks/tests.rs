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

#[test]
fn dvd_packets() {
    let mut decoder = DvdDecoder::new(Limits::default());
    // The bytes ffmpeg wrote for stereo at 24 bits whose samples were 0x100000 and 0x200000
    // plus the frame's number: four samples' high halves, then their low bytes.
    let packet = [
        0x0C, 0x81, 0x80, 0x10, 0x00, 0x20, 0x00, 0x10, 0x00, 0x20, 0x00, 0x00, 0x00, 0x01, 0x01,
        0x10, 0x00, 0x20, 0x00,
    ];
    let block = decoder.decode(&packet).unwrap();
    assert_eq!(
        (block.channels, block.sample_rate, block.bits_per_sample),
        (2, 48_000, 24)
    );
    assert_eq!(block.samples, [0x10_0000, 0x10_0001, 0x20_0000, 0x20_0001]);
    // The next packet goes on within the group.
    let block = decoder
        .decode(&[
            0x0C, 0x81, 0x80, 0x10, 0x00, 0x20, 0x00, 0x02, 0x02, 0x03, 0x03,
        ])
        .unwrap();
    assert_eq!(block.samples, [0x10_0002, 0x10_0003, 0x20_0002, 0x20_0003]);
    // Mono's come two at a time. The new format drops what was left over.
    decoder.decode(&packet).unwrap();
    let block = decoder
        .decode(&[0x0C, 0x80, 0x80, 0x10, 0x00, 0xFF, 0xFF, 0x00, 0xFE])
        .unwrap();
    assert_eq!(block.samples, [0x10_0000, -2]);
    // 20 bits, as ffmpeg decoded a packet marked so: the low bits are nibbles, high ones first.
    let block = decoder
        .decode(&[0x0C, 0x41, 0x80, 0, 1, 2, 3, 4, 5, 6, 7, 0x8A, 0x9B])
        .unwrap();
    assert_eq!(block.bits_per_sample, 20);
    assert_eq!(block.samples, [0x0_0018, 0x0_4059, 0x0_203A, 0x0_607B]);
    // 16 bits in three channels, a frame cut across two packets.
    let block = decoder
        .decode(&[0x0C, 0x02, 0x80, 0, 1, 0, 2, 0, 3, 0, 4, 0xFF])
        .unwrap();
    assert_eq!((block.len, block.samples), (1, &[1, 2, 3][..]));
    let block = decoder.decode(&[0x0C, 0x02, 0x80, 0xFB, 0, 6]).unwrap();
    assert_eq!((block.len, block.samples), (1, &[4, -5, 6][..]));
    let block = decoder.decode(&[0x0C, 0x02, 0x80, 0]).unwrap();
    assert_eq!((block.len, block.samples.len()), (0, 0));
    assert!(matches!(
        decoder.decode(&[0x0C, 0xC1, 0x80, 0, 0]),
        Err(Error::Unsupported { .. })
    ));
    assert!(matches!(
        decoder.decode(&[0x0C]),
        Err(Error::Truncated { at: 1 })
    ));
}
