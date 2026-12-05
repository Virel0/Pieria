//! Decodes AC-3 from the Matroska and MP4 files `tests/files/make.sh` made with ffmpeg, a frame
//! per block or sample, and checks the audio is that of the raw stream they were copied from.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::Path;

use pieria_ac3::Decoder;
use pieria_core::Limits;

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// The samples of `frames`, decoded one after another, interleaved.
fn decode(frames: &[Vec<u8>]) -> Vec<f32> {
    let mut decoder = Decoder::default();
    let mut out = Vec::new();
    for data in frames {
        let (frame, len) = decoder.decode(data).unwrap();
        assert_eq!(len, data.len(), "a container frame holds one sync frame");
        frame.audio.interleave(&mut out);
    }
    out
}

/// The raw stream's frames.
fn raw(name: &str) -> Vec<Vec<u8>> {
    let data = bytes(name);
    let mut decoder = Decoder::default();
    let mut frames = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let len = decoder.decode(&data[at..]).unwrap().1;
        frames.push(data[at..at + len].to_vec());
        at += len;
    }
    frames
}

#[test]
fn ac3_in_matroska() {
    let data = bytes("stereo.mkv");
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&data[..], &limits).unwrap();
    let track = &mkv.tracks[0];
    assert_eq!(track.codec_id, "A_AC3");
    let mut frames = Vec::new();
    pieria_mkv::each_frame(&data[..], &mkv, &[track.number], None, &limits, |f| {
        frames.push(f.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let samples = decode(&frames);
    assert_eq!(samples.len(), 5 * 1536 * 2);
    assert_eq!(samples, decode(&raw("stereo.ac3")));
}

#[test]
fn ac3_in_mp4() {
    let data = bytes("5.1.mp4");
    let limits = Limits::default();
    let movie = pieria_mp4::read(&data[..], &limits).unwrap();
    let track = &movie.tracks[0];
    assert!(track.entries[0].atom(b"dac3").is_some());
    let mut frames = Vec::new();
    pieria_mp4::each_sample(&data[..], &movie, &[track.id], None, &limits, |s| {
        frames.push(s.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(frames, raw("5.1.ac3"));
    assert_eq!(decode(&frames).len(), 5 * 1536 * 6);
}
