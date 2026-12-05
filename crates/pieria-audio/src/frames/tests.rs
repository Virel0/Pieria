use super::*;
use crate::sink::Trim;
use pieria_core::audio::Block;
use pieria_flac::{Encoder, Settings};

/// One frame of a stereo FLAC stream.
fn stereo_frame() -> Vec<u8> {
    let mut encoder = Encoder::new(Settings::new(48_000, 2, 16), &Limits::default()).unwrap();
    let samples: Vec<i32> = (0..2 * 192).map(|i| (i % 50) * 100).collect();
    let block = Block {
        sample_rate: 48_000,
        bits_per_sample: 16,
        channels: 2,
        len: 192,
        samples: &samples,
    };
    let mut frames = Vec::new();
    encoder.push(&block, |_| Ok(())).unwrap();
    encoder
        .finish(|f| {
            frames.extend_from_slice(f.data);
            Ok(())
        })
        .unwrap();
    frames
}

fn decode(info_channels: u8, speakers: Vec<u32>, frame: &[u8]) -> Result<usize, Error> {
    let mut info = Encoder::new(Settings::new(48_000, 2, 16), &Limits::default())
        .unwrap()
        .stream_info();
    info.channels = info_channels;
    let mut frames = Frames::Flac(
        pieria_flac::FrameDecoder::new(Some(info), Limits::default()),
        speakers,
    );
    let mut seen = 0;
    let mut each = |_: &Audio<'_>, _: &[u32]| {
        seen += 1;
        Ok(ControlFlow::Continue(()))
    };
    let mut sink = Sink::new(
        &mut each,
        Trim {
            skip: 0,
            keep: None,
        },
    );
    let (flow, _) = frames.decode(frame, &mut sink)??;
    assert!(flow.is_continue());
    Ok(seen)
}

#[test]
fn hands_on_a_flac_frame_with_its_streams_channels() {
    assert_eq!(decode(2, vec![1, 2], &stereo_frame()).unwrap(), 1);
}

#[test]
fn refuses_a_flac_frame_whose_channels_differ_from_its_streams() {
    // A stream described as mono, whose frame holds two channels: the fuzz target found this
    // in Matroska, where the speakers come from STREAMINFO and the frame's block had more.
    let got = decode(1, vec![4], &stereo_frame());
    assert!(matches!(got, Err(Error::Invalid { .. })), "{got:?}");
}
