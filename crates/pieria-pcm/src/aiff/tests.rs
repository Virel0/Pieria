use super::*;
use crate::read as read_file;

/// 44100 as an 80-bit extended float, as AIFF writers store it.
const RATE_44100: [u8; 10] = [0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0];

fn chunk(id: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((contents.len() as u32).to_be_bytes());
    out.extend(contents);
    if contents.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// A `COMM` chunk's contents, with AIFF-C's compression type if given.
fn comm(channels: i16, frames: u32, size: i16, kind: Option<&[u8; 4]>) -> Vec<u8> {
    let mut out = channels.to_be_bytes().to_vec();
    out.extend(frames.to_be_bytes());
    out.extend(size.to_be_bytes());
    out.extend(RATE_44100);
    if let Some(kind) = kind {
        out.extend(kind);
        out.extend([0, 0]);
    }
    out
}

/// An `SSND` chunk's contents: offset, block size, then `data` after `offset` bytes.
fn ssnd(offset: u32, data: &[u8]) -> Vec<u8> {
    let mut out = offset.to_be_bytes().to_vec();
    out.extend(0u32.to_be_bytes());
    out.extend(vec![0xEE; offset as usize]);
    out.extend(data);
    out
}

fn file(kind: &[u8; 4], chunks: &[Vec<u8>]) -> Vec<u8> {
    let body = chunks.concat();
    let mut out = b"FORM".to_vec();
    out.extend((body.len() as u32 + 4).to_be_bytes());
    out.extend(kind);
    out.extend(body);
    out
}

fn parse(bytes: &[u8]) -> Result<PcmFile, Error> {
    read_file(bytes, &Limits::default())
}

#[test]
fn sample_rates_as_80_bit_floats() {
    assert_eq!(extended_rate(RATE_44100), Some(44_100));
    let rate = |exponent: u16, mantissa: u64| {
        let mut b = exponent.to_be_bytes().to_vec();
        b.extend(mantissa.to_be_bytes());
        extended_rate(b.try_into().unwrap())
    };
    // 48000 = 0xBB80 × 2^0: 16 significant bits, so the exponent is 16383 + 15.
    assert_eq!(rate(16383 + 15, 0xBB80 << 48), Some(48_000));
    // 22254.5454…, an early sampling rate, rounds to the nearest.
    assert_eq!(rate(16383 + 14, 0xADDD_1745_D145_D000), Some(22_255));
    assert_eq!(rate(16383, 1 << 63), Some(1));
    assert_eq!(rate(16382, 1 << 63), Some(1), "a half rounds up");
    assert_eq!(rate(16382, 1 << 62), None, "a quarter rounds to 0");
    assert_eq!(rate(16383 + 63, u64::MAX), Some(u64::MAX));
    assert_eq!(rate(16383 + 64, 1 << 63), None);
    assert_eq!(rate(0x8000 | (16383 + 15), 0xBB80 << 48), None, "negative");
    assert_eq!(rate(0x7FFF, 0), None, "infinite");
    assert_eq!(rate(0, 0), None);
}

#[test]
fn ssnd_offset_and_the_frame_count() {
    // The data starts after the offset; COMM's count of 2 frames is fewer than the data holds.
    let bytes = file(
        b"AIFF",
        &[
            chunk(b"COMM", &comm(1, 2, 12, None)),
            chunk(b"SSND", &ssnd(3, &[1, 2, 3, 4, 5, 6])),
        ],
    );
    let f = parse(&bytes).unwrap();
    let be16 = Encoding::Signed {
        bytes: 2,
        big_endian: true,
    };
    assert_eq!(
        (f.encoding, f.valid_bits, f.frames, f.sample_rate),
        (be16, 12, 2, 44_100)
    );
    assert_eq!(f.data_at, 12 + 26 + 8 + 8 + 3);
    // The sound chunk may come first; a count past the data stops at the data.
    let bytes = file(
        b"AIFF",
        &[
            chunk(b"SSND", &ssnd(0, &[1, 2, 3])),
            chunk(b"COMM", &comm(1, 9, 8, None)),
        ],
    );
    assert_eq!(parse(&bytes).unwrap().frames, 3);
    // No frames needs no sound chunk.
    let bytes = file(b"AIFF", &[chunk(b"COMM", &comm(2, 0, 16, None))]);
    assert_eq!(parse(&bytes).unwrap().frames, 0);
}

#[test]
fn aiff_c_compression_types() {
    let types: [(&[u8; 4], Encoding); 7] = [
        (
            b"NONE",
            Encoding::Signed {
                bytes: 3,
                big_endian: true,
            },
        ),
        (
            b"twos",
            Encoding::Signed {
                bytes: 3,
                big_endian: true,
            },
        ),
        (
            b"sowt",
            Encoding::Signed {
                bytes: 3,
                big_endian: false,
            },
        ),
        (
            b"fl32",
            Encoding::Float {
                bytes: 4,
                big_endian: true,
            },
        ),
        (
            b"FL32",
            Encoding::Float {
                bytes: 4,
                big_endian: true,
            },
        ),
        (
            b"fl64",
            Encoding::Float {
                bytes: 8,
                big_endian: true,
            },
        ),
        (
            b"FL64",
            Encoding::Float {
                bytes: 8,
                big_endian: true,
            },
        ),
    ];
    for (kind, encoding) in types {
        let bytes = file(b"AIFC", &[chunk(b"COMM", &comm(2, 0, 24, Some(kind)))]);
        assert_eq!(parse(&bytes).unwrap().encoding, encoding, "{kind:?}");
    }
    // AIFF has no compression type: what follows the rate is another chunk's.
    let bytes = file(b"AIFF", &[chunk(b"COMM", &comm(2, 0, 24, Some(b"fl32")))]);
    assert_eq!(
        parse(&bytes).unwrap().encoding,
        Encoding::Signed {
            bytes: 3,
            big_endian: true
        }
    );
}

#[test]
fn what_isnt_taken() {
    let unsupported: [(Vec<u8>, &str); 4] = [
        (
            comm(2, 0, 16, Some(b"ulaw")),
            "an AIFF-C compression type not taken",
        ),
        (
            comm(2, 0, 33, Some(b"NONE")),
            "an AIFF sample size outside 1 to 32 bits",
        ),
        (
            comm(2, 0, 0, Some(b"sowt")),
            "an AIFF sample size outside 1 to 32 bits",
        ),
        (
            comm(300, 0, 16, Some(b"NONE")),
            "an AIFF file of more than 255 channels",
        ),
    ];
    for (contents, want) in unsupported {
        match parse(&file(b"AIFC", &[chunk(b"COMM", &contents)])) {
            Err(Error::Unsupported { what, .. }) => assert_eq!(what, want),
            other => panic!("{want}: {other:?}"),
        }
    }
    let invalid: [(Vec<Vec<u8>>, &str); 5] = [
        (
            vec![chunk(b"COMM", &comm(0, 0, 16, None))],
            "an AIFF file of no channels",
        ),
        (
            vec![chunk(b"COMM", &comm(-2, 0, 16, None))],
            "an AIFF file of no channels",
        ),
        (
            vec![chunk(b"COMM", comm(2, 0, 16, None).get(..17).unwrap())],
            "a COMM chunk too short",
        ),
        (
            vec![chunk(b"SSND", &ssnd(0, &[]))],
            "an AIFF file without a COMM chunk",
        ),
        (
            vec![
                chunk(b"COMM", &comm(1, 1, 8, None)),
                chunk(b"SSND", &[0; 4]),
            ],
            "an SSND chunk shorter than 8 bytes",
        ),
    ];
    for (chunks, want) in invalid {
        match parse(&file(b"AIFF", &chunks)) {
            Err(Error::Invalid { what, .. }) => assert_eq!(what, want),
            other => panic!("{want}: {other:?}"),
        }
    }
    let mut zero_rate = comm(1, 0, 16, None);
    zero_rate[8..18].fill(0);
    assert!(matches!(
        parse(&file(b"AIFF", &[chunk(b"COMM", &zero_rate)])),
        Err(Error::Invalid { .. })
    ));
    // An AIFF-C COMM must hold its compression type.
    let bytes = file(b"AIFC", &[chunk(b"COMM", &comm(1, 0, 16, None))]);
    assert!(matches!(parse(&bytes), Err(Error::Invalid { .. })));
}
