//! Decodes HEVC streams made by x265, and crafted ones, and compares every frame put out with
//! what ffmpeg's decoder puts out for it, as CRC-32s of NV12 or P010 pictures in output order
//! (`files/make.sh`, and the GPU decoders' streams beside their crate); checks that the streams
//! together reach every coding tool; and checks what is refused, tagged, concealed and bounded.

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
use pieria_headers::nal::annex_b;
use pieria_hevc::{DecodeError, Decoder, Frame, Stats};

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn own(name: &str) -> PathBuf {
    crates().join(format!("pieria-hevc/tests/files/{name}.hevc"))
}

/// The streams `files/make.sh` makes.
const OWN: [&str; 13] = [
    "intra-64",
    "inter-32",
    "main10-16",
    "lossless",
    "crop-122x90",
    "crafted-tiles",
    "crafted-uniform-tiles",
    "crafted-wavefront-10bit",
    "random-long-term",
    "random-quarters",
    "random-merge-level",
    "random-steep",
    "random-slice-lists",
];

/// Each frame's CRC-32 and size, and the stats.
type Decoded = (Vec<u32>, Vec<[u32; 2]>, Stats);

/// Decodes the Annex B stream `data` within `limits`.
fn decode_bytes(data: &[u8], limits: &Limits) -> Result<Decoded, DecodeError> {
    let mut d = Decoder::new(limits);
    let mut crcs = Vec::new();
    let mut sizes = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        let bytes = if f.bit_depth > 8 { 2 } else { 1 };
        let (w, h) = (f.size[0] as usize, f.size[1] as usize);
        assert_eq!(
            f.data.len(),
            bytes * (w * h + 2 * w.div_ceil(2) * h.div_ceil(2))
        );
        crcs.push(crc32_ieee(f.data));
        sizes.push(f.size);
        Ok(())
    };
    for nal in annex_b(data) {
        d.push(nal, &mut sink)?;
    }
    d.finish(&mut sink)?;
    Ok((crcs, sizes, d.stats()))
}

fn decode(path: &Path) -> Result<Decoded, DecodeError> {
    decode_bytes(&std::fs::read(path).unwrap(), &Limits::default())
}

/// The CRC-32s a `.crc` file beside a stream lists, one hex value a line.
fn expected(path: &Path) -> Vec<u32> {
    std::fs::read_to_string(path.with_extension("crc"))
        .unwrap()
        .lines()
        .map(|l| u32::from_str_radix(l.trim().trim_start_matches("0x"), 16).unwrap())
        .collect()
}

/// Checks that the stream at `path` decodes to ffmpeg's frames, with nothing lost.
fn matches(path: &Path) -> Stats {
    let (crcs, _, stats) = decode(path).unwrap();
    assert_eq!(crcs, expected(path), "{}", path.display());
    let lost = stats.damaged_slices + stats.concealed_blocks + stats.skipped_slices;
    assert_eq!(lost, 0, "{}", path.display());
    assert_eq!(stats.frames, crcs.len() as u64);
    stats
}

#[test]
fn own_streams_match_ffmpeg() {
    for name in OWN {
        let stats = matches(&own(name));
        assert_eq!(stats.pictures, stats.frames, "{name}");
    }
}

#[test]
fn gpu_streams_match_ffmpeg() {
    for name in ["main10", "open-gop", "pyramid", "scaling", "slices"] {
        let path = crates().join(format!("pieria-gpu/tests/files/hevc-{name}-176x144.h265"));
        matches(&path);
    }
    // A stream cut before a CRA picture: the pictures H.265 leaves out there aren't decoded.
    let cut = crates().join("pieria-gpu/tests/files/hevc-cut-176x144.h265");
    let stats = matches(&cut);
    assert!(stats.skipped_pictures > 0);
}

#[cfg(debug_assertions)]
#[test]
fn the_streams_reach_every_tool() {
    use pieria_hevc::Tool;
    let mut decoders = Vec::new();
    for name in OWN {
        let data = std::fs::read(own(name)).unwrap();
        let mut d = Decoder::new(&Limits::default());
        let mut sink = |_: &Frame<'_>| Ok(());
        for nal in annex_b(&data) {
            d.push(nal, &mut sink).unwrap();
        }
        d.finish(&mut sink).unwrap();
        decoders.push(d);
    }
    for tool in Tool::ALL {
        let count: u64 = decoders.iter().map(|d| d.tool_count(tool)).sum();
        assert!(count > 0, "{tool:?}");
    }
}

#[test]
fn other_formats_are_refused() {
    let path = crates().join("pieria-headers/tests/files/hevc-422.h265");
    let refused = decode(&path).unwrap_err();
    assert!(
        matches!(refused, DecodeError::Stream(Error::Unsupported { .. })),
        "{refused:?}"
    );
}

#[test]
fn pictures_past_the_limits_are_refused() {
    let limits = Limits {
        max_allocation: 4096,
        ..Limits::default()
    };
    let data = std::fs::read(own("inter-32")).unwrap();
    let refused = decode_bytes(&data, &limits).unwrap_err();
    assert!(
        matches!(refused, DecodeError::Stream(Error::TooLarge { .. })),
        "{refused:?}"
    );
}

#[test]
fn frames_carry_the_tag_of_their_first_slice_segment() {
    let data = std::fs::read(own("inter-32")).unwrap();
    let mut d = Decoder::new(&Limits::default());
    let mut seen = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        seen.push((f.tag.unwrap(), f.order));
        Ok(())
    };
    // Each slice segment's tag is its place among the NAL units: a picture has its first's.
    let mut firsts = Vec::new();
    for (i, nal) in annex_b(&data).into_iter().enumerate() {
        let kind = nal[0] >> 1;
        if kind < 32 && nal[2] & 0x80 != 0 {
            firsts.push(i as u64);
        }
        d.set_tag(Some(i as u64));
        d.push(nal, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    // Every picture comes out once, under its own tag; with B pictures, not in coded order.
    let mut tags: Vec<u64> = seen.iter().map(|&(tag, _)| tag).collect();
    assert_ne!(tags, firsts);
    tags.sort_unstable();
    assert_eq!(tags, firsts);
    // Within a coded video sequence, output order is order count order.
    assert!(seen.windows(2).any(|w| w[0].1 < w[1].1));
}

#[test]
fn damaged_slice_data_is_concealed_and_counted() {
    for name in ["inter-32", "crafted-tiles", "main10-16"] {
        let data = std::fs::read(own(name)).unwrap();
        let (clean, sizes, _) = decode_bytes(&data, &Limits::default()).unwrap();
        // Flip bits through the stream, a different place each time, sparing the parameter
        // sets at its start.
        for step in [61usize, 97, 131] {
            let mut bad = data.clone();
            let mut at = 200 + step;
            while at < bad.len() {
                bad[at] ^= 1 << (at % 8);
                at += step * 7;
            }
            let Ok((crcs, got, stats)) = decode_bytes(&bad, &Limits::default()) else {
                continue; // a header damaged into something refused
            };
            assert!(crcs.len() <= clean.len() + 1, "{name} {step}");
            assert!(got.iter().all(|s| sizes.contains(s)), "{name} {step}");
            let noticed = stats.damaged_slices
                + stats.skipped_slices
                + stats.dropped_pictures
                + stats.skipped_pictures
                + stats.missing_references;
            assert!(noticed > 0 || crcs != clean, "{name} {step}");
        }
    }
}

/// A stream, the byte of it to set to 255, how many blocks that loses, and the frames' CRC-32s.
type Damaged = (&'static str, usize, u64, &'static [u32]);

/// What this decoder shows for damaged data, for nothing else says what it should be. The first
/// two are what its first version, which filtered whole pictures at once, showed too. In the
/// others a slice's data, a later substream and what follows a PCM block start on an offset
/// H.265 forbids.
const DAMAGED: [Damaged; 5] = [
    (
        "inter-32",
        352,
        4,
        &[
            0x4040_96ea,
            0x53f2_1848,
            0xc4fb_b4b1,
            0xa48f_b47a,
            0xb0c6_1ff2,
            0x5047_35fa,
            0x5f66_8bc6,
            0x0ce7_6ac6,
            0xb615_d24c,
            0xea41_bcec,
            0xd825_d8ae,
            0x7644_dc7a,
        ],
    ),
    (
        "main10-16",
        88,
        18,
        &[
            0x935b_7997,
            0x168d_bc5b,
            0x1d05_938f,
            0x9a90_3b22,
            0xfd09_5af7,
            0x86d4_1a58,
            0xf560_1b91,
            0xe6d0_6a96,
        ],
    ),
    (
        "random-merge-level",
        100,
        4,
        &[
            0x2159_fc74,
            0x3b2f_c609,
            0x1b9b_a866,
            0xa300_4dfd,
            0xb016_0944,
            0x0a42_7b84,
            0xcb58_cb70,
            0xdf2b_52d2,
            0x4769_7915,
        ],
    ),
    (
        "random-merge-level",
        154,
        1,
        &[
            0x11f9_4c5b,
            0x18f1_0928,
            0x6092_830a,
            0xea6a_a6c0,
            0x7726_1c1c,
            0xe4bb_a778,
            0xc88b_afa7,
            0xca29_2f43,
            0x2f1d_fc78,
        ],
    ),
    ("crafted-tiles", 3600, 5, &[0x11fd_2fff, 0x3a9c_b787]),
];

#[test]
fn damaged_streams_keep_their_samples() {
    for (name, at, lost, want) in DAMAGED {
        let mut data = std::fs::read(own(name)).unwrap();
        data[at] = 0xFF;
        let (crcs, _, stats) = decode_bytes(&data, &Limits::default()).unwrap();
        assert_eq!(stats.concealed_blocks, lost, "{name}");
        assert!(stats.damaged_slices > 0, "{name}");
        assert_eq!(crcs, want, "{name}");
    }
}

#[test]
fn a_truncated_stream_keeps_what_it_decoded() {
    let data = std::fs::read(own("inter-32")).unwrap();
    let (clean, _, _) = decode_bytes(&data, &Limits::default()).unwrap();
    let (crcs, _, stats) = decode_bytes(&data[..data.len() * 2 / 3], &Limits::default()).unwrap();
    assert!(!crcs.is_empty() && crcs.len() < clean.len());
    assert!(stats.damaged_slices <= 1);
}

#[test]
fn a_failing_sink_ends_the_stream() {
    let data = std::fs::read(own("inter-32")).unwrap();
    let mut d = Decoder::new(&Limits::default());
    let mut taken = 0;
    let mut sink = |_: &Frame<'_>| {
        taken += 1;
        if taken == 2 {
            return Err(std::io::Error::from(std::io::ErrorKind::StorageFull));
        }
        Ok(())
    };
    let failed = annex_b(&data)
        .into_iter()
        .find_map(|nal| d.push(nal, &mut sink).err())
        .unwrap();
    let full = DecodeError::Write(std::io::ErrorKind::StorageFull);
    assert_eq!(failed, full);
    assert_eq!(d.push(&[0x40, 1], &mut sink).unwrap_err(), full);
    assert_eq!(d.finish(&mut sink).unwrap_err(), full);
    assert_eq!(taken, 2);
    assert_eq!(d.stats().frames, 1);
}

#[test]
fn a_stream_decoded_again_gives_the_same_frames() {
    // Two streams one after the other in one decoder: the second starts afresh at its IDR
    // picture, with another size and bit depth.
    let mut both = std::fs::read(own("intra-64")).unwrap();
    both.extend_from_slice(&std::fs::read(own("main10-16")).unwrap());
    let (crcs, sizes, _) = decode_bytes(&both, &Limits::default()).unwrap();
    let mut want = expected(&own("intra-64"));
    want.extend(expected(&own("main10-16")));
    assert_eq!(crcs, want);
    assert_eq!((sizes[0], sizes[2]), ([128, 96], [96, 64]));
}

/// Frames left in place, read a row at a time and whole, are the frames handed on otherwise.
#[test]
fn frames_left_in_place_are_the_frames_handed_on() {
    for name in [
        "crop-122x90",
        "main10-16",
        "inter-32",
        "crafted-wavefront-10bit",
    ] {
        let data = std::fs::read(own(name)).unwrap();
        let mut d = Decoder::new(&Limits::default());
        d.set_in_place(true);
        let mut crcs = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            assert!(f.data.is_empty(), "the samples stay where they are");
            let [w, h] = f.size.map(|s| s as usize);
            let bytes = if f.bit_depth > 8 { 2 } else { 1 };
            let mut rows = Vec::new();
            for (chroma, wide, high) in [(false, w, h), (true, 2 * w.div_ceil(2), h.div_ceil(2))] {
                let mut row = vec![0; wide * bytes];
                for y in 0..high {
                    f.row(chroma, y, &mut row);
                    rows.extend_from_slice(&row);
                }
                row.fill(77);
                f.row(chroma, high, &mut row);
                assert!(row.iter().all(|&s| s == 77), "no row past the last");
            }
            let mut whole = vec![7; 3];
            f.pack(&mut whole);
            assert!(rows == whole, "{name}");
            crcs.push(crc32_ieee(&rows));
            Ok(())
        };
        for nal in annex_b(&data) {
            d.push(nal, &mut sink).unwrap();
        }
        d.finish(&mut sink).unwrap();
        assert_eq!(crcs, decode(&own(name)).unwrap().0, "{name}");
    }
}
