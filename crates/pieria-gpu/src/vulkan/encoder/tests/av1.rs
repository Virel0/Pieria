//! The AV1 encoder on a GPU: needs one whose Vulkan driver encodes and decodes AV1, as
//! [`super::encodes_closed_segments_at_constant_qp`] says of H.264.

use super::{EncodeError, RateControl, Settings, textured};
use crate::encode::Codec;

/// Encodes 12 pictures of 352x288 in AV1 at `rate_control`, in segments of 5 (the last of 2),
/// and checks each segment starts with a temporal delimiter and the sequence header, and that
/// every unit is one key frame or inter frame as `pieria-headers` reads it. Gives the stream,
/// each segment's bytes, and the source pictures.
fn two_av1_segments(rate_control: RateControl) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let settings = Settings {
        width: 352,
        height: 288,
        frame_rate: [25, 1],
        rate_control,
        quality_level: 0,
        gop: 5,
    };
    let gpu = crate::vulkan::shared_gpu();
    let mut encoder = gpu.encoder(Codec::Av1, None, &settings).unwrap();
    // What was asked of the driver, for the record (`--nocapture`).
    eprintln!(
        "AV1 {:?}, level {:?}, sequence header overridden {}",
        encoder.plan().av1,
        encoder.plan().level,
        encoder.parameter_sets().1
    );
    let mut sources = Vec::new();
    let mut next = |picture: &mut [u8]| {
        let n = sources.len() as u32;
        if n == 12 {
            return Ok(false);
        }
        picture.copy_from_slice(&textured(n));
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
    let sizes: Vec<usize> = segments
        .iter()
        .map(|s| {
            pieria_headers::av1::temporal_units(s, &pieria_core::Limits::default())
                .unwrap()
                .len()
        })
        .collect();
    assert_eq!(sizes, [5, 5, 2], "two whole segments and a short one");
    (segments, sources)
}

/// Decodes each segment with the GPU's own AV1 decoder, from a decoder of its own, and gives
/// each picture's SSIM (all planes) against its source.
fn decoded_ssim(segments: &[Vec<u8>], sources: &[Vec<u8>]) -> Vec<f64> {
    use crate::decode::Frame;
    use pieria_quality::{Format, Layout, Scorer, Window};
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
    assert_eq!(pictures.len(), sources.len(), "every picture decoded");
    let layout = Layout::new(Format::Nv12, 352, 288, &limits).unwrap();
    let mut scorer = Scorer::new(layout, Window::Gaussian).unwrap();
    let mut reference = pieria_quality::Frame::default();
    let mut decoded = pieria_quality::Frame::default();
    pictures
        .iter()
        .zip(sources)
        .map(|(picture, source)| {
            reference.unpack(&layout, source, 0, "source").unwrap();
            decoded.unpack(&layout, picture, 0, "decoded").unwrap();
            scorer.frame(&reference, &decoded).unwrap().all
        })
        .collect()
}

/// Each segment is decoded on its own by Pieria's own Vulkan decoder and every picture compared
/// with its source: scrambled pictures, or a stream read otherwise than the driver coded it,
/// score far below.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes and decodes AV1"]
fn encodes_closed_av1_segments_that_decode_to_their_source() {
    crate::vulkan::on_gpu_thread(|| {
        for rate_control in [RateControl::ConstantQp(120), RateControl::Vbr(8_000_000)] {
            let (segments, sources) = two_av1_segments(rate_control);
            let scores = decoded_ssim(&segments, &sources);
            let bytes: usize = segments.iter().map(Vec::len).sum();
            eprintln!("{rate_control:?}: {bytes} bytes, SSIM {scores:.3?}");
            let worst = scores.iter().copied().fold(1.0, f64::min);
            assert!(worst > 0.8, "{rate_control:?}: SSIM down to {worst:.3}");
        }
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
            gop: 5,
        };
        let gpu = crate::vulkan::shared_gpu();
        assert!(matches!(
            gpu.encoder(Codec::Av1, None, &settings),
            Err(EncodeError::Unsupported(_))
        ));
    });
}
