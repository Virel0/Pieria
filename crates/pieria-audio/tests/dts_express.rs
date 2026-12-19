//! DTS Express (DTS-HD LBR alone) through the audio jobs' entry point: a stream whose frames are
//! all complete decodes to `pieria_dts::Decoder`'s stereo downmix, and one with frames
//! `pieria_dts` doesn't take as within its audibility bound of ffmpeg's decoder ends the job at
//! the first of them, so that a host leaves it to ffmpeg.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block};
use pieria_core::{Error, Limits};

fn here(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(name)
}

/// The stream's frames through `each_block`: each block's left and right channels in turn, and
/// how the job ended.
fn job(name: &str) -> (Vec<Vec<f32>>, Result<(), Error>) {
    let data = std::fs::read(here(&format!("../pieria-dts/tests/files/{name}"))).unwrap();
    let mut blocks = Vec::new();
    let ended = each_block(&data, None, &Limits::default(), |audio, speakers| {
        let Audio::Float(block) = audio else {
            panic!("DTS Express as integers");
        };
        assert_eq!((block.sample_rate, block.channels), (48_000, 2));
        assert_eq!(speakers.len(), 2);
        blocks.push(block.samples.to_vec());
        Ok(ControlFlow::Continue(()))
    });
    (blocks, ended.map(|_| ()))
}

/// What `pieria_dts::Decoder` gives each frame, and whether it is complete.
fn frames(name: &str) -> Vec<(Vec<f32>, bool)> {
    let data = std::fs::read(here(&format!("../pieria-dts/tests/files/{name}"))).unwrap();
    let mut decoder = pieria_dts::Decoder::default();
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        out.push((frame.audio.samples.to_vec(), frame.complete));
        at += len;
    }
    out
}

#[test]
fn a_stream_of_complete_frames_decodes() {
    let (blocks, ended) = job("lbr-stereo.dtshd");
    ended.unwrap();
    let want = frames("lbr-stereo.dtshd");
    assert!(want.iter().all(|f| f.1));
    let got: Vec<f32> = blocks.concat();
    let want: Vec<f32> = want.into_iter().flat_map(|f| f.0).collect();
    assert_eq!(got.len(), 20 * 2 * 4096);
    assert!(got == want);
}

#[test]
fn an_incomplete_frame_ends_the_job() {
    let want = frames("lbr-drift.dtshd");
    let first = want.iter().position(|f| !f.1).unwrap();
    assert!(first > 0);
    let (blocks, ended) = job("lbr-drift.dtshd");
    assert!(matches!(ended, Err(Error::Unsupported { .. })), "{ended:?}");
    let got: Vec<f32> = blocks.concat();
    let want: Vec<f32> = want[..first].iter().flat_map(|f| f.0.clone()).collect();
    assert!(got == want);
}
