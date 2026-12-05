use pieria_core::{Error, Limits};

use super::*;
use crate::testing::{self, Writer};

/// A stored block holding `data`, as the last block.
fn stored(data: &[u8]) -> Vec<u8> {
    let len = data.len() as u16;
    let mut header = len.to_le_bytes().to_vec();
    header.extend_from_slice(&(!len).to_le_bytes());
    Writer::default()
        .field(1, 1)
        .field(0, 2)
        .bytes(&header)
        .bytes(data)
        .finish()
}

#[test]
fn adds_up_adler_32_as_rfc_1950_defines_it() {
    assert_eq!(adler32(b""), 1);
    assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    // The deferred remainders give what taking one after every byte gives.
    let data: Vec<u8> = (0..100_000u32).map(|i| (i * 7 + 255) as u8).collect();
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &data {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    assert_eq!(adler32(&data), b << 16 | a);
    assert_eq!(adler32(&[0xFF; 20_000]), {
        let (mut a, mut b) = (1u32, 0u32);
        for _ in 0..20_000 {
            a = (a + 255) % 65521;
            b = (b + a) % 65521;
        }
        b << 16 | a
    });
}

#[test]
fn reads_a_zlib_stream_and_ignores_what_follows_it() {
    let stream = testing::zlib(&stored(b"hello"), b"hello");
    assert_eq!(zlib(&stream, &Limits::default()).unwrap(), b"hello");
    let mut more = stream.clone();
    more.extend_from_slice(b"trailing");
    assert_eq!(zlib(&more, &Limits::default()).unwrap(), b"hello");
    assert_eq!(
        inflate(&stored(b"raw"), &Limits::default()).unwrap(),
        b"raw"
    );
}

#[test]
fn refuses_bad_zlib_headers() {
    let body = &stored(b"x")[..];
    let with = |header: [u8; 2]| zlib(&[&header[..], body].concat(), &Limits::default());
    let what = |header: [u8; 2]| match with(header) {
        Err(Error::Invalid { what, .. }) => what,
        other => panic!("{other:?}"),
    };
    // 0x7A: method 10. 0x88 0x1C: a 64 KiB window, check bits right. 0x78 0x9D: check bits off.
    assert_eq!(
        what([0x7A, 0x9C]),
        "a zlib compression method other than deflate"
    );
    assert_eq!(what([0x88, 0x1C]), "a zlib window larger than 32 KiB");
    assert_eq!(
        what([0x78, 0x9D]),
        "a zlib header whose check bits don't match"
    );
    // 0x78 0xBB: a preset dictionary, check bits right.
    assert!(matches!(
        with([0x78, 0xBB]),
        Err(Error::Unsupported { at: 1, .. })
    ));
    assert_eq!(
        zlib(&[0x78], &Limits::default()),
        Err(Error::Truncated { at: 1 })
    );
}

#[test]
fn refuses_a_checksum_that_doesnt_match() {
    let mut stream = testing::zlib(&stored(b"hello"), b"hello");
    let last = stream.len() - 1;
    stream[last] ^= 1;
    let got = zlib(&stream, &Limits::default());
    assert!(
        matches!(got, Err(Error::Invalid { what, .. }) if what.contains("checksum")),
        "{got:?}"
    );
}

#[test]
fn refuses_every_cut_short_zlib_stream() {
    let stream = testing::zlib(&stored(b"hello"), b"hello");
    for len in 0..stream.len() {
        let got = zlib(&stream[..len], &Limits::default());
        assert_eq!(got, Err(Error::Truncated { at: len as u64 }), "{len}");
    }
}
