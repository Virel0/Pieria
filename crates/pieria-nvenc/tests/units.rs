//! H.264 and H.265 decoding through NVDEC on a real NVIDIA GPU. The tests that need one are
//! ignored by default, as CI has none; run them on a machine with NVIDIA's driver with
//! `cargo test -p pieria-nvenc --test units -- --ignored --test-threads=1`.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use pieria_bits::crc32_ieee;
use pieria_core::Limits;
use pieria_gpu::decode::{DecodeError, Frame};
use pieria_headers::nal::annex_b;
use pieria_nvenc::nvdec::{H264Decoder, HevcDecoder, Lending, Sink};
use pieria_nvenc::{Error, GpuPicture};

/// Every stream: its name, its pictures' size and bit depth. Between them they use B pictures as
/// references, macroblock pairs of fields, CAVLC, scaling lists, weights, several slices, open
/// groups of pictures and a window inside the picture.
const STREAMS: [(&str, [u32; 2], u8); 15] = [
    ("high-176x144.h264", [176, 144], 8),
    ("pyramid-176x144.h264", [176, 144], 8),
    ("mbaff-176x144.h264", [176, 144], 8),
    ("h264-baseline-174x142.h264", [174, 142], 8),
    ("h264-cavlc-176x144.h264", [176, 144], 8),
    ("h264-cqm-176x144.h264", [176, 144], 8),
    ("h264-window-160x128.h264", [160, 128], 8),
    ("hevc-pyramid-176x144.h265", [176, 144], 8),
    ("hevc-cut-176x144.h265", [176, 144], 8),
    ("hevc-open-gop-176x144.h265", [176, 144], 8),
    ("hevc-scaling-176x144.h265", [176, 144], 8),
    ("hevc-slices-176x144.h265", [176, 144], 8),
    ("hevc-crop-174x142.h265", [174, 142], 8),
    ("hevc-escape-176x144.h265", [176, 144], 8),
    ("hevc-main10-176x144.h265", [176, 144], 10),
];

/// H.264 streams with pictures missing, for which the one before them stands in, and the pictures they
/// decode to. With a single reference those are ffmpeg's. With five they're ffmpeg's of the stream with
/// the missing pictures written out (`tests/files/fill-gap.py`): of the stream as it is, ffmpeg's differ
/// by a few samples after the gap, where H.264 leaves them undefined (`docs/decisions/gpu-vaapi.md`).
const LOST: [(&str, &str); 2] = [
    ("h264-gaps-176x144.h264", "h264-gaps-filled-176x144.crc"),
    ("h264-lost-176x144.h264", "h264-lost-176x144.crc"),
];

/// A test file: this crate's (`tests/files/make.sh`), or else `pieria-gpu`'s or `pieria-vaapi`'s.
fn test_file(name: &str) -> PathBuf {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    ["pieria-nvenc", "pieria-gpu", "pieria-vaapi"]
        .iter()
        .map(|c| crates.join(c).join("tests/files").join(name))
        .find(|path| path.exists())
        .unwrap()
}

/// Decodes the stream `name` into `sink`, its pictures left on the GPU where `lending` says so.
fn decode(name: &str, lending: Option<Lending>, sink: &mut Sink<'_>) -> Result<(), Error> {
    let limits = Limits::default();
    let data = std::fs::read(test_file(name)).unwrap();
    macro_rules! run {
        ($decoder:expr) => {{
            let mut decoder = $decoder;
            if let Some(lending) = lending {
                decoder.set_lending(lending);
            }
            for unit in annex_b(&data) {
                decoder.push(unit, sink)?;
            }
            decoder.finish(sink)
        }};
    }
    if name.ends_with(".h264") {
        run!(H264Decoder::new(0, &limits))
    } else {
        run!(HevcDecoder::new(0, &limits))
    }
}

/// The pictures of the stream `name`, read out.
fn read_out(name: &str) -> Result<Vec<Vec<u8>>, Error> {
    let mut pictures = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        pictures.push(frame.data.to_vec());
        Ok(())
    };
    decode(name, None, &mut sink)?;
    Ok(pictures)
}

#[test]
fn decoding_without_nvidias_driver_says_it_is_unavailable() {
    // On a machine with the driver this decodes the stream, which is also right.
    for name in ["pyramid-176x144.h264", "hevc-pyramid-176x144.h265"] {
        if let Err(e) = read_out(name) {
            assert!(e.unavailable(), "{name}: {e}");
        }
    }
}

/// Checks that the pictures of each stream are those whose checksums its other file holds, ffmpeg's own
/// decoder's, bit for bit, in its order: 8-bit streams as NV12, 10-bit ones as P010.
fn assert_as_ffmpeg(streams: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for &(name, checksums) in streams {
        let expected: Vec<u32> = std::fs::read_to_string(test_file(checksums))
            .unwrap()
            .lines()
            .map(|line| u32::from_str_radix(line, 16).unwrap())
            .collect();
        let decoded = read_out(name).map(|p| p.iter().map(|p| crc32_ieee(p)).collect::<Vec<_>>());
        if decoded.as_ref() != Ok(&expected) {
            wrong.push((name, decoded, expected));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#x?}");
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn decodes_every_picture_as_ffmpeg_does() {
    let checksums = STREAMS.map(|(name, _, _)| format!("{}.crc", name.rsplit_once('.').unwrap().0));
    let streams: Vec<(&str, &str)> = STREAMS
        .iter()
        .zip(&checksums)
        .map(|((name, _, _), checksums)| (*name, checksums.as_str()))
        .collect();
    assert_as_ffmpeg(&streams);
}

/// Run apart from the others, as these streams aren't whole.
#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn repeats_the_picture_before_lost_ones() {
    assert_as_ffmpeg(&LOST);
}

/// H.265 below 144x144, NVDEC's smallest, is refused before any of it reaches the driver.
#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn refuses_pictures_below_nvdecs_smallest() {
    let refused = read_out("hevc-rows-176x136.h265");
    assert!(
        matches!(refused, Err(Error::Decode(DecodeError::Unsupported(_)))),
        "{refused:?}"
    );
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn pictures_left_on_the_gpu_are_those_read_out() {
    for (name, size, depth) in STREAMS {
        let expected = read_out(name).unwrap();
        let pictures = Rc::new(RefCell::new(Vec::<GpuPicture>::new()));
        let to = Rc::clone(&pictures);
        let lending = Lending {
            of: size,
            size: None,
            depth: None,
            to: Box::new(move |picture| to.borrow_mut().push(picture)),
        };
        let mut sink = |frame: &Frame<'_>| {
            assert!(frame.data.is_empty() && frame.size == size);
            Ok(())
        };
        decode(name, Some(lending), &mut sink).unwrap();
        let kept = pictures.take();
        assert_eq!(kept.len(), expected.len(), "{name}");
        let mut read = Vec::new();
        for (n, (picture, expected)) in kept.iter().zip(&expected).enumerate() {
            assert_eq!((picture.size(), picture.bit_depth()), (size, depth));
            picture.read(&mut read).unwrap();
            assert!(read == *expected, "{name}, picture {n}");
        }
    }
}
