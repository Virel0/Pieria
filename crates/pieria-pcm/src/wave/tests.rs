use super::*;
use crate::read as read_file;
use pieria_headers::dts_uhd::channel::{C, L, LFE1, R};

/// A chunk: its name, size and contents, with a pad byte after odd contents.
fn chunk(id: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((contents.len() as u32).to_le_bytes());
    out.extend(contents);
    if contents.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// A `fmt ` chunk's contents: format tag, channels, rate, block size, bits per sample.
fn fmt(tag: u16, channels: u16, rate: u32, block: u16, bits: u16) -> Vec<u8> {
    let mut out = tag.to_le_bytes().to_vec();
    out.extend(channels.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * u32::from(block)).to_le_bytes());
    out.extend(block.to_le_bytes());
    out.extend(bits.to_le_bytes());
    out
}

/// An extensible `fmt ` chunk's contents, with the sub-format's tag.
fn extensible(channels: u16, bits: u16, valid: u16, mask: u32, sub: u16) -> Vec<u8> {
    let mut out = fmt(EXTENSIBLE, channels, 48_000, channels * bits / 8, bits);
    out.extend(22u16.to_le_bytes());
    out.extend(valid.to_le_bytes());
    out.extend(mask.to_le_bytes());
    out.extend(sub.to_le_bytes());
    out.extend(GUID_TAIL);
    out
}

/// A file of `kind` holding `chunks`.
fn file(kind: &[u8; 4], chunks: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = chunks.concat();
    let mut out = kind.to_vec();
    out.extend((body.len() as u32 + 4).to_le_bytes());
    out.extend(b"WAVE");
    out.extend(body);
    out
}

fn parse(bytes: &[u8]) -> Result<PcmFile, Error> {
    read_file(bytes, &Limits::default())
}

#[test]
fn chunks_of_odd_length_are_padded_and_data_may_come_first() {
    let samples = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
    let bytes = file(
        b"RIFF",
        &[
            chunk(b"JUNK", &[0; 3]),
            chunk(b"data", &samples),
            chunk(b"LIST", b"INFOx"),
            chunk(b"fmt ", &fmt(PCM, 2, 8_000, 4, 16)),
        ],
    );
    let f = parse(&bytes).unwrap();
    assert_eq!(
        (f.data_at, f.frames),
        (12 + 12 + 8, 2),
        "a ninth byte is no whole frame"
    );
    assert_eq!((f.channels, f.sample_rate, f.order), (2, 8_000, vec![L, R]));
}

#[test]
fn extensible_formats() {
    let f = parse(&file(
        b"RIFF",
        &[
            chunk(b"fmt ", &extensible(4, 24, 20, 0x0F, PCM)),
            chunk(b"data", &[]),
        ],
    ))
    .unwrap();
    let le24 = Encoding::Signed {
        bytes: 3,
        big_endian: false,
    };
    assert_eq!(
        (f.encoding, f.valid_bits, f.order),
        (le24, 20, vec![L, R, C, LFE1])
    );
    // A mask of fewer speakers than channels leaves the rest unassigned; of more, the first.
    let f = parse(&file(
        b"RIFF",
        &[
            chunk(b"fmt ", &extensible(2, 32, 0, 0x4, FLOAT)),
            chunk(b"data", &[]),
        ],
    ))
    .unwrap();
    let f32le = Encoding::Float {
        bytes: 4,
        big_endian: false,
    };
    assert_eq!(
        (f.encoding, f.valid_bits, f.order, f.speakers),
        (f32le, 32, vec![C, 0], Some(C))
    );
    let f = parse(&file(
        b"RIFF",
        &[
            chunk(b"fmt ", &extensible(1, 8, 8, 0x8000_0003, PCM)),
            chunk(b"data", &[]),
        ],
    ))
    .unwrap();
    assert_eq!((f.encoding, f.order), (Encoding::Unsigned8, vec![L]));
    // No mask: no speakers.
    let f = parse(&file(
        b"RIFF",
        &[
            chunk(b"fmt ", &extensible(2, 16, 16, 0, PCM)),
            chunk(b"data", &[]),
        ],
    ))
    .unwrap();
    assert_eq!((f.speakers, f.order), (None, vec![]));
}

#[test]
fn formats_not_taken() {
    let cases: [(Vec<u8>, &str); 7] = [
        (
            fmt(0x55, 2, 44_100, 1, 0),
            "a WAV format other than PCM or float",
        ),
        (fmt(PCM, 1, 8_000, 1, 4), "a WAV sample size not taken"),
        (fmt(FLOAT, 1, 8_000, 2, 16), "a WAV sample size not taken"),
        (
            fmt(PCM, 2, 8_000, 8, 16),
            "a WAV block size other than one sample per channel",
        ),
        (
            fmt(PCM, 256, 8_000, 512, 16),
            "a WAV file of more than 255 channels",
        ),
        (
            [extensible(2, 16, 16, 3, PCM).get(..39).unwrap(), &[1]].concat(),
            "a WAV sub-format other than PCM or float",
        ),
        (
            extensible(2, 16, 16, 3, 2),
            "a WAV format other than PCM or float",
        ),
    ];
    for (contents, want) in cases {
        let bytes = file(b"RIFF", &[chunk(b"fmt ", &contents), chunk(b"data", &[])]);
        match parse(&bytes) {
            Err(Error::Unsupported { what, .. }) => assert_eq!(what, want),
            other => panic!("{want}: {other:?}"),
        }
    }
}

#[test]
fn files_that_break_the_rules() {
    let pcm = chunk(b"fmt ", &fmt(PCM, 2, 8_000, 4, 16));
    let cases: [(Vec<u8>, &str); 6] = [
        (
            file(b"RIFF", &[chunk(b"data", &[])]),
            "a WAV file without a fmt chunk",
        ),
        (
            file(b"RIFF", std::slice::from_ref(&pcm)),
            "a WAV file without a data chunk",
        ),
        (
            file(
                b"RIFF",
                &[chunk(b"fmt ", &[1, 0, 2, 0]), chunk(b"data", &[])],
            ),
            "a fmt chunk shorter than 16 bytes",
        ),
        (
            file(
                b"RIFF",
                &[
                    chunk(b"fmt ", &fmt(PCM, 0, 8_000, 0, 16)),
                    chunk(b"data", &[]),
                ],
            ),
            "a WAV file of no channels or a sample rate of 0",
        ),
        (
            file(
                b"RIFF",
                &[
                    chunk(b"fmt ", &extensible(2, 16, 24, 3, PCM)),
                    chunk(b"data", &[]),
                ],
            ),
            "more valid bits than a sample holds",
        ),
        (
            file(
                b"RF64",
                &[pcm.clone(), [b"data".as_slice(), &[0xFF; 4]].concat()],
            ),
            "a data chunk sized by a missing ds64",
        ),
    ];
    for (bytes, want) in cases {
        match parse(&bytes) {
            Err(Error::Invalid { what, .. }) => assert_eq!(what, want),
            other => panic!("{want}: {other:?}"),
        }
    }
    let mut short = extensible(2, 16, 16, 3, PCM);
    short.truncate(30);
    assert!(matches!(
        parse(&file(
            b"RIFF",
            &[chunk(b"fmt ", &short), chunk(b"data", &[])]
        )),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn a_data_chunk_longer_than_the_file_holds_what_there_is() {
    let mut data = b"data".to_vec();
    data.extend(1000u32.to_le_bytes());
    data.extend([0; 10]);
    let bytes = file(b"RIFF", &[chunk(b"fmt ", &fmt(PCM, 2, 8_000, 4, 16)), data]);
    assert_eq!(parse(&bytes).unwrap().frames, 2);
}

/// A file of `len` bytes, all of them zero but its first ones.
struct Sparse {
    start: Vec<u8>,
    len: u64,
}

impl Source for Sparse {
    fn size(&self) -> Option<u64> {
        Some(self.len)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = (self.len.saturating_sub(offset) as usize).min(buf.len());
        for (i, b) in buf.iter_mut().take(n).enumerate() {
            *b = self.start.get(offset as usize + i).copied().unwrap_or(0);
        }
        Ok(n)
    }
}

#[test]
fn rf64_and_bw64_take_the_data_size_from_ds64() {
    let data_size = 5u64 << 30;
    let mut ds64 = (data_size + 100).to_le_bytes().to_vec();
    ds64.extend(data_size.to_le_bytes());
    ds64.extend((data_size / 4).to_le_bytes());
    ds64.extend(0u32.to_le_bytes());
    for kind in [b"RF64", b"BW64"] {
        let start = file(
            kind,
            &[
                chunk(b"ds64", &ds64),
                chunk(b"fmt ", &fmt(PCM, 2, 48_000, 4, 16)),
                [b"data".as_slice(), &[0xFF; 4]].concat(),
            ],
        );
        let source = Sparse {
            len: start.len() as u64 + data_size,
            start,
        };
        let f = read_file(&source, &Limits::default()).unwrap();
        assert_eq!(f.frames, data_size / 4);
        let container = if kind == b"RF64" {
            Container::Rf64
        } else {
            Container::Bw64
        };
        assert_eq!(f.container, container);
        // The last block, past 4 GiB, reads.
        let mut decoder = crate::Decoder::new(f.encoding, 2, 48_000, Limits::default());
        let mut last = [1u8; 8];
        read_exact_at(&source, f.data_at + data_size - 8, &mut last).unwrap();
        assert_eq!(decoder.decode(&last).unwrap().len(), 2);
    }
    // In a plain RIFF file, a ds64 chunk means nothing, and a data size of 2^32 − 1 is a size.
    let bytes = file(
        b"RIFF",
        &[
            chunk(b"ds64", &ds64),
            chunk(b"fmt ", &fmt(PCM, 2, 48_000, 4, 16)),
            [b"data".as_slice(), &[0xFF; 4], &[0; 8]].concat(),
        ],
    );
    assert_eq!(parse(&bytes).unwrap().frames, 2);
}

use pieria_core::read_exact_at;
