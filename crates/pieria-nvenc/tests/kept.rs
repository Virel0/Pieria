//! Pictures NVDEC leaves on the GPU, on a real NVIDIA GPU: the same as those read out, and encoded to
//! the same bytes. The tests are ignored by default, as CI has no such GPU; run them on a machine with
//! NVIDIA's driver with `cargo test -p pieria-nvenc --test kept -- --ignored --test-threads=1`.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use pieria_core::Limits;
use pieria_gpu::decode::Frame;
use pieria_nvenc::nvdec::{Av1Decoder, Lending, Vp9Decoder};
use pieria_nvenc::{
    Codec, Error, GpuPicture, Packet, RateControl, Settings, Tuning, nvdec, open_codec,
};

/// Every stream: its name in `pieria-gpu`'s test files, its size and its bit depth.
const STREAMS: [(&str, [u32; 2], u8); 5] = [
    ("av1-access-256x144.obu", [256, 144], 8),
    ("av1-tiles-512x256.obu", [512, 256], 8),
    ("av1-grain10-256x144.obu", [256, 144], 10),
    ("vp9-tiles-512x256.ivf", [512, 256], 8),
    ("vp9-ten-bit-256x144.ivf", [256, 144], 10),
];

/// The units of the stream `name`: AV1's temporal units, or an IVF file's VP9 frames.
fn units(name: &str) -> Vec<Vec<u8>> {
    let files = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pieria-gpu/tests/files");
    let data = std::fs::read(files.join(name)).unwrap();
    if name.ends_with(".obu") {
        let units = pieria_headers::av1::temporal_units(&data, &Limits::default()).unwrap();
        return units.into_iter().map(<[u8]>::to_vec).collect();
    }
    let (mut units, mut rest) = (Vec::new(), &data[32..]);
    while !rest.is_empty() {
        let size = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
        units.push(rest[12..12 + size].to_vec());
        rest = &rest[12 + size..];
    }
    units
}

/// Decodes the stream `name` into `sink`, its pictures left on the GPU where `lending` says so.
fn decode(name: &str, lending: Option<Lending>, sink: &mut nvdec::Sink<'_>) -> Result<(), Error> {
    let limits = Limits::default();
    if name.starts_with("av1") {
        let mut decoder = Av1Decoder::new(0, &limits);
        if let Some(lending) = lending {
            decoder.set_lending(lending);
        }
        for unit in units(name) {
            decoder.push(&unit, sink)?;
        }
        return decoder.finish(sink);
    }
    let mut decoder = Vp9Decoder::new(0, &limits);
    if let Some(lending) = lending {
        decoder.set_lending(lending);
    }
    for unit in units(name) {
        decoder.push(&unit, sink)?;
    }
    decoder.finish(sink)
}

/// The pictures of the stream `name`, read out.
fn read_out(name: &str) -> Vec<Vec<u8>> {
    let mut pictures = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        pictures.push(frame.data.to_vec());
        Ok(())
    };
    decode(name, None, &mut sink).unwrap();
    pictures
}

/// The pictures of the stream `name`, left on the GPU at `size` and `depth` or their own, every one
/// held at once.
fn kept(name: &str, (size, depth): (Option<[u32; 2]>, Option<u8>)) -> Vec<GpuPicture> {
    let pictures = Rc::new(RefCell::new(Vec::new()));
    let to = Rc::clone(&pictures);
    let (_, of, _) = STREAMS.into_iter().find(|s| s.0 == name).unwrap();
    let lending = Lending {
        of,
        size,
        depth,
        to: Box::new(move |picture| to.borrow_mut().push(picture)),
    };
    let mut frames = 0;
    let mut sink = |frame: &Frame<'_>| {
        frames += 1;
        assert!(frame.data.is_empty());
        let held = pictures.borrow();
        assert_eq!((held.len(), held[frames - 1].size()), (frames, frame.size));
        Ok(())
    };
    decode(name, Some(lending), &mut sink).unwrap();
    pictures.take()
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn pictures_left_on_the_gpu_are_those_read_out() {
    for (name, size, depth) in STREAMS {
        let expected = read_out(name);
        let kept = kept(name, (None, None));
        assert_eq!(kept.len(), expected.len(), "{name}");
        let mut read = Vec::new();
        for (n, (picture, expected)) in kept.iter().zip(&expected).enumerate() {
            assert_eq!((picture.size(), picture.bit_depth()), (size, depth));
            picture.read(&mut read).unwrap();
            assert!(read == *expected, "{name}, picture {n}");
        }
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn pictures_left_on_the_gpu_come_at_the_size_asked_for() {
    // Each half picture's mean luma is within a level and a half of the whole one's.
    let mean = |luma: &[u8]| luma.iter().map(|&s| f64::from(s)).sum::<f64>() / luma.len() as f64;
    let name = "av1-tiles-512x256.obu";
    let whole = read_out(name);
    let halves = kept(name, (Some([256, 128]), None));
    assert_eq!(halves.len(), whole.len());
    let mut read = Vec::new();
    for (half, whole) in halves.iter().zip(&whole) {
        assert_eq!(half.size(), [256, 128]);
        half.read(&mut read).unwrap();
        assert_eq!(read.len(), 256 * 128 * 3 / 2);
        let (small, large) = (mean(&read[..256 * 128]), mean(&whole[..512 * 256]));
        assert!((small - large).abs() < 1.5, "{small} against {large}");
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn ten_bit_pictures_left_on_the_gpu_come_at_eight_bits_where_asked() {
    for name in ["av1-grain10-256x144.obu", "vp9-ten-bit-256x144.ivf"] {
        let tens = read_out(name);
        let eights = kept(name, (None, Some(8)));
        assert_eq!(eights.len(), tens.len(), "{name}");
        let mut read = Vec::new();
        for (eight, ten) in eights.iter().zip(&tens) {
            assert_eq!(eight.bit_depth(), 8);
            eight.read(&mut read).unwrap();
            assert_eq!(read.len() * 2, ten.len());
            // Each sample to the nearest, as Pieria's shader takes them.
            let nearest = ten.as_chunks().0.iter().map(|&t| {
                let sample = u16::from_le_bytes(t) >> 6;
                ((sample + 2) >> 2).min(255) as u8
            });
            assert!(read.iter().copied().eq(nearest), "{name}");
        }
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn encodes_pictures_left_on_the_gpu_as_those_read_out() {
    for (name, [width, height], depth) in STREAMS {
        let codec = if depth == 10 {
            Codec::Hevc10
        } else {
            Codec::H264
        };
        let settings = Settings {
            width,
            height,
            frame_rate: [30, 1],
            rate_control: RateControl::ConstantQp(28),
            gop: u32::MAX,
            preset: 4,
            tuning: Tuning::HighQuality,
            lookahead: 0,
            adaptive_quantisation: false,
            sample_aspect_ratio: None,
        };
        // The decoder has gone by then: the pictures keep the context it made.
        let (kept, read) = (kept(name, (None, None)), read_out(name));
        let encoded = |gpu: bool| {
            let mut encoder = open_codec(codec, settings, 0, &Limits::default()).unwrap();
            let mut out: Vec<Packet> = Vec::new();
            for (n, (kept, read)) in kept.iter().zip(&read).enumerate() {
                match (gpu, n) {
                    (true, _) => encoder.push_decoded(kept, n == 0, &mut out),
                    (false, 0) => encoder.push_idr(read, &mut out),
                    (false, _) => encoder.push(read, &mut out),
                }
                .unwrap();
            }
            encoder.finish(&mut out).unwrap();
            out
        };
        assert!(encoded(true) == encoded(false), "{name}");
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn refuses_to_encode_a_picture_of_another_size() {
    let settings = Settings {
        width: 512,
        height: 256,
        frame_rate: [30, 1],
        rate_control: RateControl::ConstantQp(28),
        gop: u32::MAX,
        preset: 4,
        tuning: Tuning::HighQuality,
        lookahead: 0,
        adaptive_quantisation: false,
        sample_aspect_ratio: None,
    };
    let pictures = kept("av1-access-256x144.obu", (None, None));
    let mut encoder = open_codec(Codec::H264, settings, 0, &Limits::default()).unwrap();
    let refused = encoder.push_decoded(&pictures[0], true, &mut Vec::new());
    assert!(matches!(refused, Err(Error::Settings(_))), "{refused:?}");
}
