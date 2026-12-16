//! Lossless (XLL) audio over cores with XBR, XCH or XXCH: the xll-ext-* streams the crate's frame
//! writer makes carry a lossless frame of zero residual after each core frame, so ffmpeg's decode
//! of them is its fixed-point decode of the core with its extensions, which
//! `tests/files/xll_ext.py` stored as each channel's CRC-32 in `tests/files/xll-ext-reference.txt`.
//! `FixedDecoder` and `Lossless` must give every channel bit for bit.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::path::Path;

use pieria_dts::{Core, FixedDecoder, Lossless, lossless_data};

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Each channel of `data` by speaker bit, its core decoded by `FixedDecoder` and handed to
/// `Lossless`.
fn decode(data: &[u8]) -> BTreeMap<u32, Vec<i32>> {
    let (mut fixed, mut lossless) = (FixedDecoder::default(), Lossless::default());
    let mut out: BTreeMap<u32, Vec<i32>> = BTreeMap::new();
    let mut at = 0;
    while at < data.len() {
        let found = lossless_data(&data[at..]).unwrap().unwrap();
        let core = fixed.decode(&data[at..]).unwrap();
        let core = Core {
            mask: core.speakers,
            len: core.len,
            samples: core.samples,
        };
        let decoded = lossless.decode(found.xll, true, Some(core)).unwrap();
        let speakers = (0..32)
            .map(|b| 1u32 << b)
            .filter(|b| decoded.speakers & b != 0);
        for (c, speaker) in speakers.enumerate() {
            out.entry(speaker)
                .or_default()
                .extend_from_slice(decoded.audio.channel(c).unwrap());
        }
        at += found.size;
    }
    out
}

#[test]
fn lossless_over_extended_cores_is_ffmpegs() {
    let text = String::from_utf8(bytes("xll-ext-reference.txt")).unwrap();
    let mut files: BTreeMap<&str, Vec<(u32, usize, u32)>> = BTreeMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let [name, _, bit, count, crc] = f.as_slice() else {
            panic!("a short line");
        };
        files.entry(name).or_default().push((
            bit.parse().unwrap(),
            count.parse().unwrap(),
            u32::from_str_radix(crc, 16).unwrap(),
        ));
    }
    assert_eq!(files.len(), 3);
    for (name, channels) in files {
        let decoded = decode(&bytes(name));
        let speakers: Vec<u32> = decoded.keys().copied().collect();
        let want: Vec<u32> = channels.iter().map(|c| c.0).collect();
        assert_eq!(speakers, want, "{name}");
        for (bit, count, crc) in channels {
            let samples = &decoded[&bit];
            assert_eq!(samples.len(), count, "{name} {bit:#x}");
            let raw: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            assert_eq!(pieria_bits::crc32_ieee(&raw), crc, "{name} {bit:#x}");
        }
    }
}

#[test]
fn x96_stays_refused_in_fixed_point() {
    // The 96 kHz XXCH and X96 stream: its core's 64-band filter bank in fixed point wasn't
    // measured, so lossless audio over it is refused.
    let data = bytes("ext-hra.dtshd");
    let e = FixedDecoder::default().decode(&data).unwrap_err();
    assert!(matches!(e, pieria_core::Error::Unsupported { .. }), "{e:?}");
}

#[test]
fn damaged_extension_data_are_refused_in_fixed_point() {
    // The XCH sync word of the first frame broken: what ffmpeg's decoder joins lossless
    // channels to then wasn't observed, so the frame is refused, not taken as damage.
    let mut data = bytes("xll-ext-xch.dtshd");
    let core = pieria_headers::dts::parse_core(&data).unwrap();
    let at = (0..core.size - 4)
        .rev()
        .find(|&i| data[i..i + 4] == [0x5A; 4])
        .unwrap();
    data[at] ^= 1;
    let e = FixedDecoder::default().decode(&data).unwrap_err();
    assert!(matches!(e, pieria_core::Error::Unsupported { .. }), "{e:?}");
    // The XBR header's CRC of the first frame broken.
    let mut data = bytes("xll-ext-xbr.dtshd");
    let core = pieria_headers::dts::parse_core(&data).unwrap();
    let whole = pieria_headers::dts::describe(&data).unwrap();
    data[core.size + whole.substream.unwrap().header_size + 12] ^= 1;
    let e = FixedDecoder::default().decode(&data).unwrap_err();
    assert!(matches!(e, pieria_core::Error::Unsupported { .. }), "{e:?}");
}
