use std::ops::ControlFlow;

use pieria_core::Limit;

use super::*;
use crate::blocks::tests::{ebml_header, simple};
use crate::testing::{el, master, text, uint as u};
use crate::{Compression, each_frame, first_frames, ids, read};

/// `data` as a zlib stream of one stored block.
fn stored_zlib(data: &[u8]) -> Vec<u8> {
    let len = data.len() as u16;
    [
        &[0x78, 0x01, 0x01][..],
        &len.to_le_bytes(),
        &(!len).to_le_bytes(),
        data,
        &pieria_inflate::adler32(data).to_be_bytes(),
    ]
    .concat()
}

/// A content encoding: compression with `algorithm` over `scope`, then `more` encodings.
fn encodings(algorithm: u64, scope: u64, more: &[Vec<u8>]) -> Vec<u8> {
    let mut list = vec![master(
        ids::CONTENT_ENCODING,
        &[
            u(ids::CONTENT_ENCODING_SCOPE, scope),
            master(
                ids::CONTENT_COMPRESSION,
                &[u(ids::CONTENT_COMP_ALGO, algorithm)],
            ),
        ],
    )];
    list.extend_from_slice(more);
    master(ids::CONTENT_ENCODINGS, &list)
}

/// A file whose subtitle track 1 has its frames, and its codec private data where `scope`
/// says, compressed with zlib: a BlockGroup with `first` and a duration, then a SimpleBlock
/// with "two" and "three" laced (Xiph).
fn file(scope: u64, private: &[u8], first: &[u8]) -> Vec<u8> {
    let track = master(
        ids::TRACK_ENTRY,
        &[
            u(ids::TRACK_NUMBER, 1),
            u(ids::TRACK_TYPE, 17),
            text(ids::CODEC_ID, "S_TEXT/ASS"),
            el(ids::CODEC_PRIVATE, private),
            encodings(0, scope, &[]),
        ],
    );
    let info = master(ids::INFO, &[u(ids::TIMESTAMP_SCALE, 1_000_000)]);
    let (two, three) = (stored_zlib(b"two"), stored_zlib(b"three"));
    let laced = [&[0x01, two.len() as u8][..], &two, &three].concat();
    let t = 0i16.to_be_bytes();
    let block = el(ids::BLOCK, &[&[0x81, t[0], t[1], 0][..], first].concat());
    let group = master(ids::BLOCK_GROUP, &[block, u(ids::BLOCK_DURATION, 500)]);
    let cluster = master(
        ids::CLUSTER,
        &[
            u(ids::CLUSTER_TIMESTAMP, 0),
            group,
            simple(1, 600, 0x82, &laced),
        ],
    );
    [
        ebml_header(),
        master(
            ids::SEGMENT,
            &[info, master(ids::TRACKS, &[track]), cluster],
        ),
    ]
    .concat()
}

/// A frame's timestamp, duration and data.
type Got = (i64, Option<u64>, Vec<u8>);

fn every_frame(data: &[u8], limits: &Limits) -> Result<Vec<Got>, Error> {
    let mkv = read(data, limits)?;
    let mut out = Vec::new();
    each_frame(data, &mkv, &[1], None, limits, |f| {
        out.push((f.timestamp, f.duration, f.data));
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(out)
}

/// Where `part` starts in `data`.
fn find(data: &[u8], part: &[u8]) -> u64 {
    data.windows(part.len()).position(|w| w == part).unwrap() as u64
}

#[test]
fn decompresses_frames_and_codec_private_data_compressed_with_zlib() {
    let data = file(3, &stored_zlib(b"[Script Info]"), &stored_zlib(b"one"));
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!(mkv.tracks[0].codec_private, b"[Script Info]");
    let want = [
        (0, Some(500), b"one".to_vec()),
        (600, None, b"two".to_vec()),
        (600, None, b"three".to_vec()),
    ];
    assert_eq!(every_frame(&data, &Limits::default()).unwrap(), want);
    let first = first_frames(data.as_slice(), &mkv, &[1], 2, &Limits::default()).unwrap();
    let first: Vec<_> = first.into_iter().map(|f| f.data).collect();
    assert_eq!(first, [b"one".to_vec(), b"two".to_vec()]);
}

#[test]
fn leaves_codec_private_data_alone_unless_its_scope_says() {
    let data = file(1, b"[Script Info]", &stored_zlib(b"one"));
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!(mkv.tracks[0].codec_private, b"[Script Info]");
    assert_eq!(every_frame(&data, &Limits::default()).unwrap().len(), 3);
}

#[test]
fn places_a_broken_frames_error_in_the_file() {
    let mut first = stored_zlib(b"one");
    let last = first.len() - 1;
    first[last] ^= 1;
    let data = file(1, b"", &first);
    let got = every_frame(&data, &Limits::default());
    // The checksum starts four bytes before the frame's end.
    let at = find(&data, &first) + first.len() as u64 - 4;
    assert!(
        matches!(got, Err(Error::Invalid { at: a, what }) if a == at && what.contains("checksum")),
        "{got:?}"
    );
    // Cut short: the file is whole, so the frame is invalid, not the file truncated.
    let short = &stored_zlib(b"one")[..6];
    let data = file(1, b"", short);
    let got = every_frame(&data, &Limits::default());
    assert_eq!(
        got,
        Err(Error::Invalid {
            at: find(&data, short) + 6,
            what: "a zlib stream that ends early"
        })
    );
}

#[test]
fn places_errors_in_laced_frames_and_codec_private_data() {
    // The second laced frame, "three", with its checksum broken.
    let data = file(1, b"", &stored_zlib(b"one"));
    let three = stored_zlib(b"three");
    let at = find(&data, &three) as usize;
    let mut broken = data.clone();
    broken[at + three.len() - 1] ^= 1;
    let got = every_frame(&broken, &Limits::default());
    let checksum_at = (at + three.len() - 4) as u64;
    assert!(
        matches!(got, Err(Error::Invalid { at, .. }) if at == checksum_at),
        "{got:?}"
    );
    // Codec private data whose zlib header's check bits are off.
    let private = [0x78, 0x9D, 0x01];
    let data = file(2, &private, &stored_zlib(b"one"));
    let got = read(data.as_slice(), &Limits::default());
    let private_at = find(&data, &private);
    assert!(
        matches!(got, Err(Error::Invalid { at, .. }) if at == private_at + 1),
        "{got:?}"
    );
}

/// A zlib stream of a fixed-code block: a zero, then `matches` copies of 258 bytes from one
/// back, then the end.
fn zeros(matches: usize) -> Vec<u8> {
    // Fixed codes: literal 0 is 00110000, length 258 (code 285) 11000101, distance 1 (code 0)
    // 00000, end of block 0000000. Packed least significant bit first, but each code most
    // significant first; the block's header is bits 1 (last) and 1, 0 (fixed codes).
    let mut bits: Vec<u8> = vec![1, 1, 0];
    let mut code = |code: u32, len: u32| bits.extend((0..len).rev().map(|i| (code >> i & 1) as u8));
    code(0b0011_0000, 8);
    for _ in 0..matches {
        code(0b1100_0101, 8);
        code(0, 5);
    }
    code(0, 7);
    let deflate: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().enumerate().map(|(i, b)| b << i).sum())
        .collect();
    let zeros = vec![0; 1 + matches * 258];
    [
        &[0x78, 0x9C][..],
        &deflate,
        &pieria_inflate::adler32(&zeros).to_be_bytes(),
    ]
    .concat()
}

#[test]
fn stops_a_compressed_frame_at_the_allocation_limit() {
    let data = file(1, b"", &zeros(200));
    let frames = every_frame(&data, &Limits::default()).unwrap();
    assert_eq!(frames[0].2, vec![0; 1 + 200 * 258]);
    let limits = Limits {
        max_allocation: 10_000,
        ..Limits::default()
    };
    let got = every_frame(&data, &limits);
    assert!(
        matches!(
            got,
            Err(Error::TooLarge {
                limit: Limit::Allocation,
                ..
            })
        ),
        "{got:?}"
    );
}

#[test]
fn restores_only_what_it_can() {
    let data = file(1, b"", &stored_zlib(b"one"));
    let mut t = read(data.as_slice(), &Limits::default()).unwrap().tracks[0].clone();
    let with = |t: &mut Track, algorithm, scope| {
        t.compression = Some(Compression {
            algorithm,
            settings: vec![0xAB],
            scope,
        });
    };
    assert!(matches!(restore(&t), Some(Restore::Zlib)));
    with(&mut t, 3, 1);
    assert!(matches!(restore(&t), Some(Restore::Prefix([0xAB]))));
    with(&mut t, 1, 2);
    assert!(matches!(restore(&t), Some(Restore::Prefix([]))));
    for algorithm in [1, 2, 4] {
        with(&mut t, algorithm, 1);
        assert!(restore(&t).is_none(), "{algorithm}");
    }
    with(&mut t, 0, 1);
    t.encrypted = true;
    assert!(restore(&t).is_none());
    t.compression = None;
    assert!(restore(&t).is_none());
}

#[test]
fn refuses_zlib_frames_of_an_encrypted_track() {
    let encrypted = master(ids::CONTENT_ENCODING, &[u(ids::CONTENT_ENCODING_TYPE, 1)]);
    let track = master(
        ids::TRACK_ENTRY,
        &[
            u(ids::TRACK_NUMBER, 1),
            u(ids::TRACK_TYPE, 17),
            text(ids::CODEC_ID, "S_TEXT/UTF8"),
            encodings(0, 1, &[encrypted]),
        ],
    );
    let info = master(ids::INFO, &[u(ids::TIMESTAMP_SCALE, 1_000_000)]);
    let cluster = master(
        ids::CLUSTER,
        &[
            u(ids::CLUSTER_TIMESTAMP, 0),
            simple(1, 0, 0x80, &stored_zlib(b"one")),
        ],
    );
    let data = [
        ebml_header(),
        master(
            ids::SEGMENT,
            &[info, master(ids::TRACKS, &[track]), cluster],
        ),
    ]
    .concat();
    let got = every_frame(&data, &Limits::default());
    assert!(matches!(got, Err(Error::Unsupported { .. })), "{got:?}");
}

/// A file whose track 1 has `encodings` and `private`, and one block of `frame`.
fn encoded(encodings: Vec<u8>, private: &[u8], frame: &[u8]) -> Vec<u8> {
    let track = master(
        ids::TRACK_ENTRY,
        &[
            u(ids::TRACK_NUMBER, 1),
            u(ids::TRACK_TYPE, 17),
            text(ids::CODEC_ID, "S_TEXT/ASS"),
            el(ids::CODEC_PRIVATE, private),
            encodings,
        ],
    );
    let info = master(ids::INFO, &[u(ids::TIMESTAMP_SCALE, 1_000_000)]);
    let cluster = master(
        ids::CLUSTER,
        &[u(ids::CLUSTER_TIMESTAMP, 0), simple(1, 0, 0x80, frame)],
    );
    [
        ebml_header(),
        master(
            ids::SEGMENT,
            &[info, master(ids::TRACKS, &[track]), cluster],
        ),
    ]
    .concat()
}

fn copied(data: &[u8]) -> Result<Vec<u8>, crate::WriteError> {
    let limits = Limits::default();
    let mkv = read(data, &limits).unwrap();
    crate::copy(data, &mkv, std::io::Cursor::new(Vec::new()), &limits).map(|c| c.into_inner())
}

#[test]
fn frames_compressed_twice_are_refused_rather_than_half_restored() {
    let twice = master(
        ids::CONTENT_ENCODING,
        &[
            u(ids::CONTENT_ENCODING_SCOPE, 1),
            master(ids::CONTENT_COMPRESSION, &[u(ids::CONTENT_COMP_ALGO, 0)]),
        ],
    );
    let data = encoded(
        encodings(0, 1, &[twice]),
        b"",
        &stored_zlib(&stored_zlib(b"one")),
    );
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    assert!(mkv.tracks[0].chained_compression);
    let got = every_frame(&data, &Limits::default());
    assert!(matches!(got, Err(Error::Unsupported { .. })), "{got:?}");
    assert!(copied(&data).is_err());
}

#[test]
fn a_copy_refuses_codec_private_data_it_cant_restore() {
    let header = b"[Script Info]";
    // Header stripping, bzip2 and LZO on the codec private data alone: the frames are whole,
    // the codec private data isn't, so the copy can't store it as plain.
    for algorithm in [3, 1, 2] {
        let data = encoded(encodings(algorithm, 2, &[]), &header[4..], b"one");
        let got = copied(&data);
        assert!(
            matches!(
                got,
                Err(crate::WriteError::Input(Error::Unsupported { .. }))
            ),
            "{algorithm}: {got:?}"
        );
    }
    // Compressed with zlib, it's restored, and the copy stores it plain.
    let data = encoded(
        encodings(0, 3, &[]),
        &stored_zlib(header),
        &stored_zlib(b"one"),
    );
    let copy = copied(&data).unwrap();
    let mkv = read(copy.as_slice(), &Limits::default()).unwrap();
    assert_eq!(mkv.tracks[0].codec_private, header);
    assert_eq!(mkv.tracks[0].compression, None);
    assert_eq!(every_frame(&copy, &Limits::default()).unwrap()[0].2, b"one");
}
