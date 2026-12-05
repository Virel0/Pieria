//! Decompresses the streams `tests/files/make.sh` made with Python's zlib module, and checks
//! each gives back the text it was made from.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::{Error, Limit, Limits};
use pieria_inflate::{inflate, zlib};

fn file(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

#[test]
fn gives_back_the_text_at_every_level_and_strategy() {
    let text = file("text.txt");
    // Level 0 stores; the fixed strategy uses fixed codes; the rest dynamic codes.
    for name in [
        "text-0.zz",
        "text-1.zz",
        "text-6.zz",
        "text-9.zz",
        "text-fixed.zz",
        "text-huffman.zz",
        "text-rle.zz",
    ] {
        assert_eq!(
            zlib(&file(name), &Limits::default()).unwrap(),
            text,
            "{name}"
        );
    }
    let raw = file("text.deflate");
    assert_eq!(inflate(&raw, &Limits::default()).unwrap(), text);
}

#[test]
fn refuses_every_cut_short_stream_and_every_changed_byte_it_notices() {
    let stream = file("text-9.zz");
    for len in 0..stream.len() {
        assert!(zlib(&stream[..len], &Limits::default()).is_err(), "{len}");
    }
    // A changed byte either breaks the stream or changes the text, which the checksum catches.
    for at in 0..stream.len() {
        let mut changed = stream.clone();
        changed[at] ^= 0x10;
        assert!(zlib(&changed, &Limits::default()).is_err(), "{at}");
    }
}

#[test]
fn reads_a_megabyte_of_zeros_from_a_kilobyte_unless_the_limit_is_lower() {
    let zeros = file("zeros.zz");
    let out = zlib(&zeros, &Limits::default()).unwrap();
    assert_eq!(out, vec![0; 1 << 20]);
    let limits = Limits {
        max_allocation: 1 << 19,
        ..Limits::default()
    };
    assert!(matches!(
        zlib(&zeros, &limits),
        Err(Error::TooLarge {
            limit: Limit::Allocation,
            ..
        })
    ));
}
