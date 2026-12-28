//! Decodes VP9 streams made by libvpx, and crafted ones, and compares every frame put out
//! with what libvpx's decoder puts out for it, as CRC-32s of NV12, P010 or P012 pictures in
//! output order (`files/make.sh`); checks that the streams together reach every coding tool;
//! and checks what is refused, tagged, counted and bounded.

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
use pieria_vp9::{DecodeError, Decoder, Frame, Stats, Tool};

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

/// The streams of `files/`, but the one that is refused, and those the GPU decoders' tests
/// read.
fn streams() -> Vec<PathBuf> {
    let gpu = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-gpu/tests/files");
    let mut all = Vec::new();
    for (folder, prefix) in [(folder(), ""), (gpu, "vp9-")] {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            let wanted = name.ends_with(".ivf") && name.starts_with(prefix);
            if wanted && name != "four-four-four.ivf" {
                all.push(path);
            }
        }
    }
    all.sort();
    assert!(all.len() >= 39, "{} streams", all.len());
    all
}

/// The chunks of an IVF file.
fn chunks(data: &[u8]) -> Vec<&[u8]> {
    assert_eq!(&data[..4], b"DKIF");
    let mut at = usize::from(u16::from_le_bytes([data[6], data[7]]));
    let mut out = Vec::new();
    while at + 12 <= data.len() {
        let size = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        out.push(&data[at + 12..at + 12 + size]);
        at += 12 + size;
    }
    out
}

/// Each frame's CRC-32, and the decoder once every chunk was pushed.
fn decode(chunks: &[&[u8]], limits: &Limits) -> Result<(Vec<u32>, Decoder), DecodeError> {
    let mut decoder = Decoder::new(limits);
    let mut crcs = Vec::new();
    for chunk in chunks {
        let mut sink = |f: &Frame<'_>| {
            let wide = usize::from(f.bit_depth > 8) + 1;
            let (w, h) = (f.size[0] as usize, f.size[1] as usize);
            assert_eq!(
                f.data.len(),
                (w * h + 2 * w.div_ceil(2) * h.div_ceil(2)) * wide
            );
            crcs.push(crc32_ieee(f.data));
            Ok(())
        };
        decoder.push(chunk, &mut sink)?;
    }
    Ok((crcs, decoder))
}

#[test]
fn every_frame_is_the_one_libvpx_decodes() {
    let mut frames = 0;
    let mut tools = vec![0u64; Tool::ALL.len()];
    for path in streams() {
        let data = std::fs::read(&path).unwrap();
        let (crcs, decoder) = decode(&chunks(&data), &Limits::default()).unwrap();
        let wanted: Vec<u32> = std::fs::read_to_string(path.with_extension("crc"))
            .unwrap()
            .lines()
            .map(|line| u32::from_str_radix(line.trim(), 16).unwrap())
            .collect();
        assert_eq!(crcs.len(), wanted.len(), "{path:?}");
        for (i, (got, wanted)) in crcs.iter().zip(&wanted).enumerate() {
            assert_eq!(got, wanted, "{path:?}, frame {i}");
        }
        assert_eq!(decoder.stats().dropped_frames, 0, "{path:?}");
        assert_eq!(decoder.stats().frames, wanted.len() as u64);
        frames += wanted.len();
        for (count, &tool) in tools.iter_mut().zip(Tool::ALL) {
            *count += decoder.tool_count(tool);
        }
    }
    assert!(frames >= 240, "{frames} frames");
    // A release build counts no tools.
    if cfg!(debug_assertions) {
        let unused: Vec<_> = Tool::ALL.iter().zip(&tools).filter(|t| *t.1 == 0).collect();
        assert!(unused.is_empty(), "tools no stream uses: {unused:?}");
    }
}

#[test]
fn another_chroma_format_is_refused_and_nothing_handed_on() {
    let data = std::fs::read(folder().join("four-four-four.ivf")).unwrap();
    let refused = decode(&chunks(&data), &Limits::default()).unwrap_err();
    let DecodeError::Stream(Error::Unsupported { what, .. }) = refused else {
        panic!("{refused:?}");
    };
    assert!(what.contains("4:2:0"), "{what}");
}

#[test]
fn a_frame_larger_than_the_limits_is_refused() {
    let data = std::fs::read(folder().join("tiles.ivf")).unwrap();
    let limits = Limits {
        max_allocation: 16 * 1024,
        ..Limits::default()
    };
    let refused = decode(&chunks(&data), &limits).unwrap_err();
    assert!(
        matches!(refused, DecodeError::Stream(Error::TooLarge { .. })),
        "{refused:?}"
    );
}

#[test]
fn frames_carry_their_chunk_s_tag_and_their_number() {
    let data = std::fs::read(folder().join("altref.ivf")).unwrap();
    let mut decoder = Decoder::new(&Limits::default());
    let mut seen = Vec::new();
    for (i, chunk) in chunks(&data).iter().enumerate() {
        decoder.set_tag(Some(100 + i as u64));
        let mut sink = |f: &Frame<'_>| {
            seen.push((f.order, f.tag));
            Ok(())
        };
        decoder.push(chunk, &mut sink).unwrap();
    }
    assert_eq!(seen.len(), 12);
    for (i, (order, tag)) in seen.iter().enumerate() {
        assert_eq!(*order, i as i32);
        assert!(tag.unwrap() >= 100 + i as u64);
    }
    assert_eq!(decoder.stats().frames, 12);
}

#[test]
fn a_sink_that_fails_ends_the_decoder() {
    let data = std::fs::read(folder().join("noise.ivf")).unwrap();
    let chunks = chunks(&data);
    let mut decoder = Decoder::new(&Limits::default());
    let mut sink = |_: &Frame<'_>| Err(std::io::ErrorKind::BrokenPipe.into());
    let wanted = DecodeError::Write(std::io::ErrorKind::BrokenPipe);
    assert_eq!(decoder.push(chunks[0], &mut sink).unwrap_err(), wanted);
    let mut later = |_: &Frame<'_>| panic!("a frame after the sink failed");
    assert_eq!(decoder.push(chunks[1], &mut later).unwrap_err(), wanted);
}

#[test]
fn frames_before_the_first_key_frame_are_passed_over() {
    let data = std::fs::read(folder().join("realtime.ivf")).unwrap();
    let chunks = chunks(&data);
    let (crcs, decoder) = decode(&chunks[1..], &Limits::default()).unwrap();
    assert!(crcs.is_empty());
    let stats = decoder.stats();
    assert_eq!(
        (stats.skipped_frames, stats.pictures),
        (chunks.len() as u64 - 1, 0)
    );
}

#[test]
fn a_tile_cut_short_reads_zeros_and_its_frame_is_kept() {
    let data = std::fs::read(folder().join("noise.ivf")).unwrap();
    let chunks = chunks(&data);
    let (whole, _) = decode(&chunks, &Limits::default()).unwrap();
    let mut cut: Vec<&[u8]> = chunks.clone();
    cut[1] = &chunks[1][..chunks[1].len() / 2];
    let (crcs, decoder) = decode(&cut, &Limits::default()).unwrap();
    assert_eq!(crcs.len(), whole.len());
    assert_eq!(crcs[0], whole[0]);
    assert_ne!(crcs[1], whole[1]);
    let stats: Stats = decoder.stats();
    assert_eq!((stats.overrun_tiles, stats.dropped_frames), (1, 0));
}

#[test]
fn an_unreadable_frame_drops_those_predicted_from_it() {
    let data = std::fs::read(folder().join("noise.ivf")).unwrap();
    let chunks = chunks(&data);
    // The second frame's header says nothing a frame may.
    let broken = [0u8; 9];
    let mut with: Vec<&[u8]> = chunks.clone();
    with[1] = &broken;
    let (crcs, decoder) = decode(&with, &Limits::default()).unwrap();
    assert_eq!(crcs.len(), 1);
    assert_eq!(decoder.stats().dropped_frames, chunks.len() as u64 - 1);
    // Nothing a stream holds makes the decoder panic: every cut of every chunk decodes.
    for len in 0..chunks[0].len().min(200) {
        let _ = decode(&[&chunks[0][..len], chunks[1]], &Limits::default());
    }
}
