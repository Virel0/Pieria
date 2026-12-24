//! Decodes AV1 streams made by SVT-AV1, and crafted ones, and compares every frame put out
//! with what dav1d puts out for it, as CRC-32s of NV12 or P010 pictures in output order
//! (`files/make.sh`); checks that the streams together reach every coding tool; and checks
//! what is refused, tagged, counted as damaged and bounded.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};

use pieria_av1dec::{DecodeError, Decoder, Frame, Stats};
use pieria_bits::crc32_ieee;
use pieria_core::{Error, Limits};
use pieria_headers::av1::temporal_units;

fn own(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/files/{name}.obu"))
}

/// The streams `files/make.sh` makes.
const OWN: [&str; 23] = [
    "svt-intra",
    "svt-intra10",
    "svt-screen",
    "svt-lossless",
    "svt-intrabc",
    "svt-inter",
    "svt-pyramid10",
    "svt-scaled",
    "svt-filters",
    "svt-selfguided",
    "svt-superres",
    "svt-oversized",
    "svt-grain10",
    "crafted-76",
    "crafted-83",
    "crafted-85",
    "crafted-122",
    "crafted-134",
    "crafted-144",
    "crafted-187",
    "crafted-195",
    "crafted-205",
    "crafted-217",
];

/// Those of them whose film grain changes their frames, which have the frames without it
/// in `NAME.plain.crc`.
const GRAINED: [&str; 7] = [
    "svt-grain10",
    "crafted-83",
    "crafted-122",
    "crafted-144",
    "crafted-187",
    "crafted-205",
    "crafted-217",
];

/// Each frame's CRC-32 and size, and the stats.
type Decoded = (Vec<u32>, Vec<[u32; 2]>, Stats);

/// A monochrome frame's luma as `files/make.sh` hashes it: a byte a sample at 8 bits, and at
/// 10 each sample in the low ten bits of two bytes.
fn luma(f: &Frame<'_>) -> Vec<u8> {
    let (w, h) = (f.size[0] as usize, f.size[1] as usize);
    if f.bit_depth == 8 {
        return f.data[..w * h].to_vec();
    }
    let (samples, _) = f.data[..2 * w * h].as_chunks::<2>();
    samples
        .iter()
        .flat_map(|&s| (u16::from_le_bytes(s) >> 6).to_le_bytes())
        .collect()
}

/// Decodes the OBU stream `data` within `limits`, a temporal unit at a time.
fn decode_bytes(data: &[u8], limits: &Limits) -> Result<Decoded, DecodeError> {
    decode_with(data, limits, true)
}

/// As [`decode_bytes`], with the stream's film grain added to its frames or left out.
fn decode_with(data: &[u8], limits: &Limits, grain: bool) -> Result<Decoded, DecodeError> {
    let mut d = Decoder::new(limits);
    d.set_film_grain(grain);
    let mut crcs = Vec::new();
    let mut sizes = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        let bytes = if f.bit_depth > 8 { 2 } else { 1 };
        let (w, h) = (f.size[0] as usize, f.size[1] as usize);
        assert_eq!(
            f.data.len(),
            bytes * (w * h + 2 * w.div_ceil(2) * h.div_ceil(2))
        );
        crcs.push(if f.monochrome {
            crc32_ieee(&luma(f))
        } else {
            crc32_ieee(f.data)
        });
        sizes.push(f.size);
        Ok(())
    };
    for unit in temporal_units(data, limits)? {
        d.push(unit, &mut sink)?;
    }
    d.finish(&mut sink)?;
    Ok((crcs, sizes, d.stats()))
}

/// The CRC-32s the file `path` lists, one hex value a line.
fn crcs_in(path: &Path) -> Vec<u32> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| u32::from_str_radix(l.trim().trim_start_matches("0x"), 16).unwrap())
        .collect()
}

/// Checks that `path` decodes to the frames of `want`, with film grain or without, and
/// holds nothing damaged.
fn check_frames(path: &Path, want: &[u32], grain: bool) {
    let name = path.display();
    let data = std::fs::read(path).unwrap();
    let (crcs, _, stats) = decode_with(&data, &Limits::default(), grain).unwrap();
    assert_eq!(crcs.len(), want.len(), "{name}: frames");
    for (i, (got, want)) in crcs.iter().zip(want).enumerate() {
        assert_eq!(got, want, "{name}: frame {i}, film grain {grain}");
    }
    let clean = Stats {
        pictures: stats.pictures,
        frames: want.len() as u64,
        ..Stats::default()
    };
    assert_eq!(stats, clean, "{name}");
}

#[test]
fn every_frame_is_what_dav1d_decodes() {
    for name in OWN {
        let path = own(name);
        let with_grain = crcs_in(&path.with_extension("crc"));
        check_frames(&path, &with_grain, true);
        // Without film grain a stream that has none decodes the same, and one that has
        // some to other frames.
        if GRAINED.contains(&name) {
            let plain = crcs_in(&path.with_extension("plain.crc"));
            assert_ne!(plain, with_grain, "{name}");
            check_frames(&path, &plain, false);
        } else {
            check_frames(&path, &with_grain, false);
        }
    }
}

/// The AV1 streams the tests of `pieria-gpu` and `pieria-headers` hold, made by SVT-AV1 for
/// other purposes: hierarchical prediction with loop restoration, a stream cut at its second
/// key frame, film grain at ten bits, superres, tiles.
#[test]
fn the_streams_of_other_crates_decode_too() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    // These come with the frames dav1d decodes, without film grain.
    for name in ["access", "cut", "grain10", "superres"] {
        let path = crates.join(format!("pieria-gpu/tests/files/av1-{name}-256x144.obu"));
        check_frames(&path, &crcs_in(&path.with_extension("crc")), false);
    }
    let path = crates.join("pieria-gpu/tests/files/av1-tiles-512x256.obu");
    check_frames(&path, &crcs_in(&path.with_extension("crc")), false);
    // The rest must decode whole: every frame its headers show, nothing dropped or concealed.
    let folder = crates.join("pieria-headers/tests/files/av1");
    let mut streams = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "obu") {
            continue;
        }
        let data = std::fs::read(&path).unwrap();
        let (crcs, _, stats) = decode_bytes(&data, &Limits::default()).unwrap();
        let clean = Stats {
            pictures: stats.pictures,
            frames: crcs.len() as u64,
            skipped_pictures: stats.skipped_pictures,
            ..Stats::default()
        };
        assert_eq!(stats, clean, "{}", path.display());
        assert!(!crcs.is_empty(), "{}", path.display());
        streams += 1;
    }
    assert!(streams >= 12, "{streams} streams");
}

/// The tools no committed stream reaches; unit tests check each against the specification's
/// formulas instead.
#[cfg(debug_assertions)]
const UNREACHED: [pieria_av1dec::Tool; 0] = [];

#[cfg(debug_assertions)]
#[test]
fn the_streams_reach_every_tool() {
    let limits = Limits::default();
    let mut counts = vec![0u64; pieria_av1dec::Tool::ALL.len()];
    for name in OWN {
        let data = std::fs::read(own(name)).unwrap();
        let mut d = Decoder::new(&limits);
        let mut sink = |_: &Frame<'_>| Ok(());
        for unit in temporal_units(&data, &limits).unwrap() {
            d.push(unit, &mut sink).unwrap();
        }
        for (count, &tool) in counts.iter_mut().zip(pieria_av1dec::Tool::ALL) {
            *count += d.tool_count(tool);
        }
    }
    for (&count, &tool) in counts.iter().zip(pieria_av1dec::Tool::ALL) {
        let reached = count > 0;
        assert_eq!(
            reached,
            !UNREACHED.contains(&tool),
            "{tool:?} is reached {count} times"
        );
    }
}

#[test]
fn frames_carry_the_tag_of_the_unit_that_shows_them() {
    let data = std::fs::read(own("svt-intra")).unwrap();
    let limits = Limits::default();
    let mut d = Decoder::new(&limits);
    let mut seen = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        seen.push((f.order, f.tag));
        Ok(())
    };
    for (i, unit) in temporal_units(&data, &limits)
        .unwrap()
        .into_iter()
        .enumerate()
    {
        d.set_tag(Some(100 + i as u64));
        d.push(unit, &mut sink).unwrap();
    }
    assert_eq!(seen, [(0, Some(100)), (1, Some(101))]);
}

#[test]
fn a_frame_says_whether_its_film_grain_was_left_out() {
    let limits = Limits::default();
    for (name, grained) in [("svt-grain10", true), ("svt-inter", false)] {
        let data = std::fs::read(own(name)).unwrap();
        for added in [true, false] {
            let mut d = Decoder::new(&limits);
            d.set_film_grain(added);
            let mut frames = 0;
            let mut sink = |f: &Frame<'_>| {
                assert_eq!(f.grain_left_out, grained && !added, "{name}, {added}");
                frames += 1;
                Ok(())
            };
            for unit in temporal_units(&data, &limits).unwrap() {
                d.push(unit, &mut sink).unwrap();
            }
            assert!(frames > 0);
        }
    }
}

#[test]
fn a_frame_past_the_limits_is_refused() {
    let data = std::fs::read(own("svt-intra")).unwrap();
    let tight = Limits {
        max_allocation: 4096,
        ..Limits::default()
    };
    let refused = decode_bytes(&data, &tight).unwrap_err();
    assert!(
        matches!(refused, DecodeError::Stream(Error::TooLarge { .. })),
        "{refused:?}"
    );
}

#[test]
fn a_failing_sink_ends_the_decoding() {
    let data = std::fs::read(own("svt-intra")).unwrap();
    let limits = Limits::default();
    let mut d = Decoder::new(&limits);
    let mut sink = |_: &Frame<'_>| Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
    let units = temporal_units(&data, &limits).unwrap();
    let broken = DecodeError::Write(std::io::ErrorKind::BrokenPipe);
    assert_eq!(d.push(units[0], &mut sink), Err(broken.clone()));
    assert_eq!(d.push(units[1], &mut sink), Err(broken.clone()));
    assert_eq!(d.finish(&mut sink), Err(broken));
}

#[test]
fn a_cut_tile_is_counted_and_the_stream_goes_on() {
    let data = std::fs::read(own("svt-intra")).unwrap();
    let limits = Limits::default();
    let units = temporal_units(&data, &limits).unwrap();
    // The first unit's last OBU, its frame, loses its last bytes, and says so in its size:
    // the frame's only tile ends early.
    let obus = pieria_headers::av1::obus(units[0]).unwrap();
    let frame = obus.last().unwrap();
    let kept = frame.payload.len() - 40;
    assert!(
        kept >= 128 && frame.payload.len() < 16384,
        "a size of two bytes either way"
    );
    let mut cut = units[0][..=frame.offset].to_vec();
    cut.extend([(kept & 0x7F) as u8 | 0x80, (kept >> 7) as u8]);
    cut.extend(&frame.payload[..kept]);
    let cut = &cut[..];
    let mut d = Decoder::new(&limits);
    let mut frames = 0;
    let mut sink = |_: &Frame<'_>| {
        frames += 1;
        Ok(())
    };
    d.push(cut, &mut sink).unwrap();
    d.push(units[1], &mut sink).unwrap();
    let stats = d.stats();
    assert_eq!((frames, stats.damaged_tiles), (2, 1));
    assert!(stats.concealed_blocks > 0);
}

#[test]
fn an_unreadable_unit_is_dropped_whole() {
    let data = std::fs::read(own("svt-intra")).unwrap();
    let limits = Limits::default();
    let units = temporal_units(&data, &limits).unwrap();
    let mut d = Decoder::new(&limits);
    let mut sink = |_: &Frame<'_>| Ok(());
    // An OBU claiming more bytes than the unit has.
    d.push(&[0x12, 0x00, 0x32, 0x7F], &mut sink).unwrap();
    d.push(units[0], &mut sink).unwrap();
    let stats = d.stats();
    assert_eq!((stats.dropped_units, stats.frames), (1, 1));
}

#[test]
fn other_profiles_are_refused_as_unsupported() {
    // A sequence header of the High profile: seq_profile 1 in its first three bits.
    let mut data = std::fs::read(own("svt-intra")).unwrap();
    let limits = Limits::default();
    let at = data.iter().position(|&b| b == 0x0A).unwrap();
    data[at + 2] |= 0b0010_0000;
    let refused = decode_bytes(&data, &limits).unwrap_err();
    assert!(
        matches!(refused, DecodeError::Stream(Error::Unsupported { .. })),
        "{refused:?}"
    );
}
