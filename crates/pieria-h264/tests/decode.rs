//! Decodes H.264 streams made by x264 and compares every frame put out with what ffmpeg's
//! decoder puts out for it, as CRC-32s of NV12 pictures in output order (`files/make.sh`), and
//! checks what is refused.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};

use pieria_bits::crc32_ieee;
use pieria_core::{Error, Limits};
use pieria_h264::{DecodeError, Decoder, Frame, Stats};
use pieria_headers::nal::annex_b;

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Each frame's CRC-32 and size, and the stats.
type Decoded = (Vec<u32>, Vec<[u32; 2]>, Stats);

/// Decodes the Annex B stream at `path`.
fn decode(path: &Path) -> Result<Decoded, DecodeError> {
    let data = std::fs::read(path).unwrap();
    let mut d = Decoder::new(&Limits::default());
    let mut crcs = Vec::new();
    let mut sizes = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        crcs.push(crc32_ieee(f.data));
        sizes.push(f.size);
        Ok(())
    };
    for nal in annex_b(&data) {
        d.push(nal, &mut sink)?;
    }
    d.finish(&mut sink)?;
    Ok((crcs, sizes, d.stats()))
}

/// The CRC-32s a `.crc` file beside a stream lists, one hex value a line.
fn expected(path: &Path) -> Vec<u32> {
    std::fs::read_to_string(path.with_extension("crc"))
        .unwrap()
        .lines()
        .map(|l| u32::from_str_radix(l.trim().trim_start_matches("0x"), 16).unwrap())
        .collect()
}

/// Checks that the stream at `path` decodes to ffmpeg's frames, the first `upto` of them if
/// given, cleanly.
fn matches(path: &Path, upto: Option<usize>) {
    let (crcs, _, stats) = decode(path).unwrap();
    let want = expected(path);
    let n = upto.unwrap_or(want.len());
    assert_eq!(crcs.len(), want.len(), "{}: frame count", path.display());
    assert_eq!(&crcs[..n], &want[..n], "{}: frames", path.display());
    if upto.is_none() {
        assert_eq!(stats.damaged_slices, 0, "{}", path.display());
        assert_eq!(stats.concealed_macroblocks, 0, "{}", path.display());
    }
}

#[test]
fn intra_streams_match_ffmpeg() {
    matches(
        &crates().join("pieria-h264/tests/files/cavlc-intra-nodb.h264"),
        None,
    );
}

/// What decoding `path` is refused for.
fn refusal(path: &Path) -> &'static str {
    match decode(path) {
        Err(DecodeError::Stream(Error::Unsupported { what, .. })) => what,
        other => panic!("{}: not refused: {other:?}", path.display()),
    }
}

#[test]
fn refuses_what_it_does_not_decode() {
    let cases = [
        (
            "pieria-headers/tests/files/h264-422.h264",
            "H.264 High 4:2:2 profile",
        ),
        (
            "pieria-headers/tests/files/h264-hdr10.h264",
            "H.264 High 10 profile",
        ),
        (
            "pieria-headers/tests/files/h264/high444.h264",
            "H.264 High 4:4:4 profiles",
        ),
        (
            "pieria-headers/tests/files/h264/mbaff.h264",
            "H.264 MBAFF frames",
        ),
        (
            "pieria-gpu/tests/files/mbaff-176x144.h264",
            "H.264 MBAFF frames",
        ),
        (
            "pieria-vaapi/tests/files/h264-cavlc-176x144.h264",
            "H.264 P and B slices (a later part of this decoder)",
        ),
        (
            "pieria-gpu/tests/files/high-176x144.h264",
            "H.264 CABAC (a later part of this decoder)",
        ),
    ];
    for (path, what) in cases {
        assert_eq!(refusal(&crates().join(path)), what, "{path}");
    }
}
