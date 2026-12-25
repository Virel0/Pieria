//! A decoder inside [`Hosted`] is fed and timed as it is alone, checked without a GPU with the
//! processor's H.264 decoder in NVDEC's place.

use std::cell::OnceCell;

use super::*;
use crate::gpu_decode::cpu::CpuDecoder;
use crate::gpu_decode::hosted::Hosted;

#[test]
fn a_hosted_decoders_pictures_keep_their_frames_times() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/h264-pyramid-176x144.mkv");
    // The pictures' times and CRC-32s through the decoder alone.
    let (alone, _, ended) = decoded_on_the_processor(&path);
    assert_eq!(ended, Ok(24));
    let limits = Limits::default();
    let source = std::fs::File::open(&path).unwrap();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let (stream, codec) = video_stream(&report, 0).unwrap();
    let Details::Video(details) = &stream.details else {
        panic!("no video")
    };
    let input = video::Input {
        source: &source,
        file: &File::Matroska(&mkv),
        stream,
        codec,
        tracks: Tracks {
            video: stream.id,
            audio: None,
            reorder_frames: details.reorder_frames.unwrap_or(0),
            frame_rate: details.frame_rate.unwrap_or((1, 1)),
            audio_samples: None,
        },
        start: None,
    };
    let wanted = crate::gpu_decode::process::Wanted::default();
    let processing = video::Processing {
        wanted: &wanted,
        script: None,
        seen: None,
    };
    let mut got = Vec::new();
    let threads = pieria_core::Threads::new(2);
    let decoded = pieria_h264::decode_threaded(threads, limits, |d| {
        use crate::gpu_decode::container::tests::crc32;
        let vulkan = OnceCell::new();
        let cpu = Decoder::Cpu(Box::new(CpuDecoder::new(d, &limits)));
        let mut hosted = Decoder::Hosted(Box::new(Hosted::new(cpu, &vulkan, &limits)));
        let mut out = |f: &pieria_gpu::decode::Frame<'_>, ns| {
            got.push((ns, crc32(f.data)));
            Ok(())
        };
        let mut on_device = |_| {};
        let pictures = video::decode(&input, &mut hosted, &processing, (&mut out, &mut on_device));
        // Nothing was processed, so Vulkan was never opened.
        assert!(vulkan.get().is_none());
        pictures.map_err(|f| f.message)
    });
    assert_eq!(decoded.ok(), Some(Ok(24)));
    assert_eq!(got, alone);
}
