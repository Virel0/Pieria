//! Decodes the FLAC frames of the Matroska and MP4 files `tests/files/make.sh` made with
//! ffmpeg, one frame per block or sample as RFC 9639, 10 maps them, checking the audio against
//! the MD5 that the track's STREAMINFO carries: the MD5 of what the encoder was given.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::Limits;
use pieria_flac::{Block, BlockMd5, FrameDecoder, Md5};
use pieria_headers::flac;

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Decodes `frames` with STREAMINFO `info`, as a container's track gives them, and checks the
/// audio against its MD5; gives the samples per channel.
fn decode_frames(info: flac::StreamInfo, frames: &[Vec<u8>]) -> u64 {
    let mut decoder = FrameDecoder::new(Some(info), Limits::default());
    let mut md5 = Md5::new();
    let mut samples = 0;
    for data in frames {
        let (block, len): (Block, usize) = decoder.decode(data).unwrap();
        assert_eq!(len, data.len(), "a container frame holds one FLAC frame");
        assert_eq!(
            (block.channels, block.bits_per_sample, block.sample_rate),
            (info.channels, info.bits_per_sample, info.sample_rate)
        );
        block.update_md5(&mut md5);
        samples += block.len as u64;
    }
    assert_eq!(md5.finish(), info.md5);
    samples
}

/// A Matroska file's STREAMINFO and frames.
fn matroska(name: &str) -> (flac::StreamInfo, Vec<Vec<u8>>) {
    let data = bytes(name);
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&data[..], &limits).unwrap();
    let track = &mkv.tracks[0];
    assert_eq!(track.codec_id, "A_FLAC");
    let info = flac::parse_header(&track.codec_private).unwrap();
    let mut frames = Vec::new();
    pieria_mkv::each_frame(&data[..], &mkv, &[track.number], None, &limits, |f| {
        frames.push(f.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (info, frames)
}

#[test]
fn flac_in_matroska() {
    // ffprobe: 2205 samples, 44100 Hz, stereo, 16 bits.
    let (info, frames) = matroska("stereo.mkv");
    assert_eq!(decode_frames(info, &frames), 2205);
}

#[test]
fn order_32_with_empty_first_partitions() {
    // ffmpeg's encoder asked for order 32 and partition order 8 uses partitions of 32 samples
    // in its 1024-sample frames, leaving the first empty (docs/observations/flac-partitions.md).
    let (info, frames) = matroska("order-32.mkv");
    assert_eq!(decode_frames(info, &frames), 2205);
}

#[test]
fn flac_in_mp4() {
    let data = bytes("surround.mp4");
    let limits = Limits::default();
    let movie = pieria_mp4::read(&data[..], &limits).unwrap();
    let track = &movie.tracks[0];
    let dfla = track.entries[0].atom(b"dfLa").unwrap();
    let info = flac::parse_dfla(dfla).unwrap();
    let mut frames = Vec::new();
    pieria_mp4::each_sample(&data[..], &movie, &[track.id], None, &limits, |s| {
        frames.push(s.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    // ffprobe: 960 samples, 48000 Hz, 5.1, 24 bits.
    assert_eq!(info.bits_per_sample, 24);
    assert_eq!(decode_frames(info, &frames), 960);
}
