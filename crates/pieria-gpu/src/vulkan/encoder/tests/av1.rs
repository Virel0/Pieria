//! The AV1 encoder on a GPU: needs one whose Vulkan driver encodes and decodes AV1, as
//! [`super::encodes_closed_segments_at_constant_qp`] says of H.264.

use super::{EncodeError, RateControl, Settings, textured};
use crate::encode::Codec;

/// The test pictures' size.
const SIZE: [usize; 2] = [352, 288];

/// Picture `n` of the test source in `codec`'s format: NV12, or for 10 bits the same samples
/// in P010 (each in the top bits of two little-endian bytes).
fn source(codec: Codec, n: u32) -> Vec<u8> {
    let picture = textured(n);
    if codec == Codec::Av1_10 {
        picture
            .iter()
            .flat_map(|&s| (u16::from(s) << 8).to_le_bytes())
            .collect()
    } else {
        picture
    }
}

/// Encodes `count` pictures of 352x288 in `codec` at `rate_control`, in segments of `gop`, and
/// checks each segment starts with a temporal delimiter and the sequence header. Gives each
/// segment's bytes and the source pictures.
fn encode(
    codec: Codec,
    rate_control: RateControl,
    gop: u32,
    count: u32,
) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let settings = Settings {
        width: 352,
        height: 288,
        frame_rate: [25, 1],
        rate_control,
        quality_level: 0,
        sample_aspect_ratio: None,
        gop,
    };
    let gpu = crate::vulkan::shared_gpu();
    let mut encoder = gpu.encoder(codec, None, &settings).unwrap();
    // What was asked of the driver, for the record (`--nocapture`).
    eprintln!(
        "{codec:?} {:?}, level {:?}, sequence header overridden {}",
        encoder.plan().av1,
        encoder.plan().level,
        encoder.parameter_sets().1
    );
    let mut sources = Vec::new();
    let mut next = |picture: &mut [u8]| {
        let n = sources.len() as u32;
        if n == count {
            return Ok(false);
        }
        picture.copy_from_slice(&source(codec, n));
        sources.push(picture.to_vec());
        Ok(true)
    };
    let mut segments = Vec::new();
    loop {
        let mut out = Vec::new();
        let stats = encoder.encode_segment(&mut next, &mut out).unwrap();
        if stats.pictures == 0 {
            break;
        }
        assert_eq!(stats.bytes, out.len() as u64);
        assert!(out.starts_with(&[0x12, 0x00]), "a temporal delimiter first");
        assert_eq!(
            out.get(2..2 + encoder.header().len()),
            Some(encoder.header())
        );
        segments.push(out);
    }
    let limits = pieria_core::Limits::default();
    let sizes: Vec<u32> = segments
        .iter()
        .map(|s| {
            pieria_headers::av1::temporal_units(s, &limits)
                .unwrap()
                .len() as u32
        })
        .collect();
    let mut expected = vec![gop; (count / gop) as usize];
    if !count.is_multiple_of(gop) {
        expected.push(count % gop);
    }
    assert_eq!(sizes, expected, "whole segments and a short one");
    (segments, sources)
}

/// Decodes each segment with the GPU's own AV1 decoder, from a decoder of its own, and gives
/// each picture as decoded.
fn decode(segments: &[Vec<u8>]) -> Vec<Vec<u8>> {
    use crate::decode::Frame;
    let limits = pieria_core::Limits::default();
    let gpu = crate::vulkan::shared_gpu();
    let mut pictures: Vec<Vec<u8>> = Vec::new();
    for segment in segments {
        let mut decoder = gpu.av1_decoder(None, &limits);
        let mut sink = |frame: &Frame<'_>| {
            assert_eq!(frame.size, [352, 288]);
            pictures.push(frame.data.to_vec());
            Ok(())
        };
        for unit in pieria_headers::av1::temporal_units(segment, &limits).unwrap() {
            decoder.push(unit, &mut sink).unwrap();
        }
        decoder.finish(&mut sink).unwrap();
    }
    pictures
}

/// The luma samples of `picture`, in `codec`'s format, as numbers (P010 as 10-bit samples).
fn luma(codec: Codec, picture: &[u8]) -> Vec<f64> {
    let samples = SIZE[0] * SIZE[1];
    if codec == Codec::Av1_10 {
        let (pairs, _) = picture.as_chunks::<2>();
        pairs
            .iter()
            .take(samples)
            .map(|b| f64::from(u16::from_le_bytes(*b) >> 6))
            .collect()
    } else {
        picture[..samples].iter().map(|&s| f64::from(s)).collect()
    }
}

/// Luma PSNR in dB of `decoded` against `source`, both in `codec`'s format.
fn luma_psnr(codec: Codec, decoded: &[u8], source: &[u8]) -> f64 {
    let peak: f64 = if codec == Codec::Av1_10 {
        1023.0
    } else {
        255.0
    };
    let (a, b) = (luma(codec, decoded), luma(codec, source));
    let mse = a
        .iter()
        .zip(&b)
        .map(|(x, y)| (x - y) * (x - y))
        .sum::<f64>()
        / a.len() as f64;
    10.0 * (peak * peak / mse.max(1e-9)).log10()
}

/// Checks every picture of each `gop`-long segment decodes as well as that segment's key
/// frame, within `margin` dB: a frame predicted from a reference the encoder kept otherwise than
/// its stream decodes drifts away from its source, by 6 to 21 dB within five frames on one
/// driver (`docs/observations/vulkan-av1-encode.md`). At a constant quantizer every frame comes
/// within a few tenths of a dB of its key frame; rate control gives key frames more bits, by 6 dB
/// on one clip. Gives each picture's PSNR.
fn no_drift(
    codec: Codec,
    (segments, sources): (&[Vec<u8>], &[Vec<u8>]),
    gop: usize,
    margin: f64,
) -> Vec<f64> {
    let pictures = decode(segments);
    assert_eq!(pictures.len(), sources.len(), "every picture decoded");
    let scores: Vec<f64> = pictures
        .iter()
        .zip(sources)
        .map(|(d, s)| luma_psnr(codec, d, s))
        .collect();
    for (n, segment) in scores.chunks(gop).enumerate() {
        let key = segment[0];
        for (i, &score) in segment.iter().enumerate().skip(1) {
            assert!(
                score > key - margin,
                "segment {n}, picture {i}: {score:.2} dB against its key frame's {key:.2}"
            );
        }
    }
    scores
}

/// Each segment is decoded on its own by Pieria's own Vulkan decoder and every picture compared
/// with its source and with its segment's key frame: scrambled pictures, a stream read otherwise
/// than the driver coded it, or frames that drift from their key frame all fail.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes and decodes AV1"]
fn encodes_closed_av1_segments_that_decode_to_their_source() {
    crate::vulkan::on_gpu_thread(|| {
        for rate_control in [RateControl::ConstantQp(120), RateControl::Vbr(8_000_000)] {
            let (segments, sources) = encode(Codec::Av1, rate_control, 5, 12);
            let margin = match rate_control {
                RateControl::ConstantQp(_) => 3.0,
                RateControl::Cbr(_) | RateControl::Vbr(_) => 10.0,
            };
            let scores = no_drift(Codec::Av1, (&segments, &sources), 5, margin);
            let bytes: usize = segments.iter().map(Vec::len).sum();
            eprintln!("{rate_control:?}: {bytes} bytes, PSNR-Y {scores:.2?}");
        }
    });
}

/// As [`encodes_closed_av1_segments_that_decode_to_their_source`], over a segment of 60
/// pictures and the start of another, at 8 and 10 bits: drift grows with each frame predicted
/// from a drifting one, and 10-bit pictures are uploaded and referenced in their own format.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes and decodes AV1"]
fn long_av1_segments_keep_to_their_key_frame_at_8_and_10_bits() {
    crate::vulkan::on_gpu_thread(|| {
        for codec in [Codec::Av1, Codec::Av1_10] {
            let (segments, sources) = encode(codec, RateControl::ConstantQp(120), 60, 64);
            let scores = no_drift(codec, (&segments, &sources), 60, 3.0);
            let worst = scores.iter().copied().fold(f64::MAX, f64::min);
            eprintln!(
                "{codec:?}: key frames {:.2} and {:.2}, worst {worst:.2}",
                scores[0], scores[60]
            );
        }
    });
}

/// At 1080p30 and the default bitrate ([`crate::encode::av1::default_bitrate`]), the stream claims level 4.0, no higher than 5.1,
/// and every second of it keeps that level's `MainMbps`: the driver's VBR overshoots its
/// target, by half on one clip (`docs/observations/vulkan-av1-encode.md`). The pictures are a
/// changing gradient under grain of up to 12 levels, about the grainy clip measured there; under
/// grain of 40 the driver keeps to no target and the stream passes the level
/// (`docs/decisions/vulkan-av1-encode.md`).
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes AV1"]
fn the_default_bitrate_keeps_1080p30_within_its_level() {
    use crate::encode::av1::{LEVELS, default_bitrate};
    crate::vulkan::on_gpu_thread(|| {
        let (w, h) = (1920usize, 1080usize);
        let bitrate = default_bitrate([1920, 1080], [30, 1]);
        let settings = Settings {
            width: 1920,
            height: 1080,
            frame_rate: [30, 1],
            rate_control: RateControl::Vbr(bitrate),
            quality_level: 0,
            sample_aspect_ratio: None,
            gop: 60,
        };
        let gpu = crate::vulkan::shared_gpu();
        let mut encoder = gpu.encoder(Codec::Av1, None, &settings).unwrap();
        let level = encoder.plan().level.idc;
        assert_eq!(level, 8, "4.0");
        let mut state = 0x2545_F491u32;
        let mut n = 0usize;
        let mut next = |picture: &mut [u8]| {
            if n == 90 {
                return Ok(false);
            }
            for (i, sample) in picture.iter_mut().enumerate() {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let (x, y) = (i % w, (i / w) % h);
                *sample = ((x / 4 + y / 3 + 5 * n) as u32 + state % 12) as u8;
            }
            n += 1;
            Ok(true)
        };
        let limits = pieria_core::Limits::default();
        let mut units = Vec::new();
        loop {
            let mut out = Vec::new();
            if encoder
                .encode_segment(&mut next, &mut out)
                .unwrap()
                .pictures
                == 0
            {
                break;
            }
            let segment = pieria_headers::av1::temporal_units(&out, &limits).unwrap();
            units.extend(segment.iter().map(|u| u.len() as u64 * 8));
        }
        assert_eq!(units.len(), 90);
        let most = LEVELS
            .iter()
            .find(|l| l.seq_level_idx == level)
            .map(|l| l.main_kbps * 1_000)
            .unwrap();
        let peak = units.windows(30).map(|s| s.iter().sum::<u64>()).max();
        let total: u64 = units.iter().sum();
        eprintln!(
            "{bitrate} bit/s asked: {} bit/s, the most in a second {peak:?}, level 4.0 {most}",
            total / 3
        );
        assert!(peak.is_some_and(|p| p <= most));
    });
}

/// Needs a Vulkan loader; a size no device takes is refused before any session is made.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes AV1"]
fn refuses_an_av1_picture_no_device_takes() {
    crate::vulkan::on_gpu_thread(|| {
        let settings = Settings {
            width: 16_384,
            height: 16_384,
            frame_rate: [25, 1],
            rate_control: RateControl::ConstantQp(120),
            quality_level: 0,
            sample_aspect_ratio: None,
            gop: 5,
        };
        let gpu = crate::vulkan::shared_gpu();
        assert!(matches!(
            gpu.encoder(Codec::Av1, None, &settings),
            Err(EncodeError::Unsupported(_))
        ));
    });
}
