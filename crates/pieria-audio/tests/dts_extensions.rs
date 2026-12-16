//! DTS with the core's extensions through the audio jobs' entry point: a stream whose
//! extensions `pieria-dts` decodes gives their channels, and one with an extension it steps over
//! is refused, so the host can leave it to ffmpeg.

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

/// The speakers of the stream in `pieria-dts`'s test file `name`, or what refused it.
fn speakers(name: &str) -> Result<Vec<u32>, Error> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-dts/tests/files")
        .join(name);
    let data = std::fs::read(path).unwrap();
    let mut out = Vec::new();
    each_block(&data, None, &Limits::default(), |audio, speakers| {
        assert!(matches!(audio, Audio::Float(_)));
        out = speakers.to_vec();
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(out)
}

#[test]
fn extension_channels_come_through() {
    // 6.1: the core's channels by location, then XCH's centre surround.
    assert_eq!(
        speakers("ext-xch.dts").unwrap(),
        [0x2, 0x1, 0x4, 0x8, 0x10, 0x20, 0x40]
    );
}

#[test]
fn frames_with_extensions_stepped_over_are_refused() {
    // An XXCH set of three channels: the decoder steps over it and marks the frame incomplete.
    assert!(matches!(
        speakers("ext-refused.dts"),
        Err(Error::Unsupported { .. })
    ));
}
