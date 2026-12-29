//! Decodes audio from the ASF files `pieria-asf`'s `tests/files/make.sh` made with ffmpeg: where
//! each block sits on the file's timeline, and how much of it there is.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    missing_docs,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::Path;

use pieria_audio::{Audio, each_block_from, each_block_timed};
use pieria_core::{Error, Limits};

fn read(name: &str) -> Vec<u8> {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-asf/tests/files");
    std::fs::read(files.join(name)).unwrap()
}

/// Where stream `stream`'s blocks sit, and how many samples each has.
fn placed(name: &str, stream: usize) -> Vec<(i64, usize)> {
    let mut out = Vec::new();
    let each = |audio: &Audio<'_>, _: &[u32], at| {
        out.push((at, audio.len()));
        Ok(ControlFlow::Continue(()))
    };
    let data = read(name);
    let limits = Limits::default();
    each_block_from(
        data.as_slice(),
        Some(stream),
        &limits,
        300_000_000,
        |_| {},
        each,
    )
    .unwrap();
    out
}

#[test]
fn blocks_follow_on_from_the_first_ones_time() {
    // ffprobe: the stream's start_time; ffmpeg: the samples it decodes.
    for (name, stream, start, samples) in [
        ("h264-aac.wmv", 1, 2832, 39_936),
        ("wmv1-mp3-ac3.wmv", 1, 0, 25_344),
        ("wmv1-mp3-ac3.wmv", 2, 864, 24_576),
        ("mjpeg-pcm.wmv", 1, 0, 4800),
        ("mp3.wma", 0, 0, 27_648),
        ("several.wma", 0, 0, 27_648),
        ("spread.wma", 0, 864, 24_576),
    ] {
        let blocks = placed(name, stream);
        let mut next = start;
        for (at, len) in blocks {
            assert_eq!(at, next, "{name}");
            next += i64::try_from(len).unwrap();
        }
        assert_eq!(next - start, samples, "{name} stream {stream}");
    }
}

#[test]
fn every_blocks_own_time_agrees_with_the_count() {
    let mut count = 0.0;
    let data = read("mp3.wma");
    each_block_timed(
        data.as_slice(),
        None,
        &Limits::default(),
        None,
        |audio, _, timed| {
            let timed = timed.unwrap();
            assert!((timed.at - count).abs() <= timed.within, "{count}");
            count += audio.len() as f64;
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    assert!(count > 0.0);
}

#[test]
fn windows_media_audio_is_refused() {
    let data = read("wmv2-wmav2.wmv");
    let refused = each_block_timed(
        data.as_slice(),
        Some(1),
        &Limits::default(),
        None,
        |_, _, _| Ok(ControlFlow::Continue(())),
    );
    assert!(matches!(refused, Err(Error::Unsupported { .. })));
}
