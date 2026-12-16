//! DTS with the core's extensions through the audio jobs' entry point: a stream whose
//! extensions `pieria-dts` decodes gives their channels, one with an extension it steps over is
//! refused, so the host can leave it to ffmpeg, and frames whose extension was damaged are
//! counted.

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

#[test]
fn xxch_layouts_ffmpeg_does_not_decode_are_refused() {
    // Two XXCH sets of one channel each, which ffmpeg's decoder doesn't implement: alone, and
    // with lossless audio over them, which its fixed-point core can't be checked against either.
    for name in ["ext-xxch-sets.dtshd", "xll-ext-xxch-sets.dtshd"] {
        assert!(
            matches!(speakers(name), Err(Error::Unsupported { .. })),
            "{name}"
        );
    }
}

#[test]
fn damaged_extensions_are_counted() {
    // The second frame's XCH sync word broken: its core comes through with the centre surround
    // silent, and the host is told one frame came damaged.
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pieria-dts/tests/files/ext-xch.dts");
    let mut data = std::fs::read(path).unwrap();
    let sync = [0x5a; 4];
    let at = (0..data.len() - 4)
        .rev()
        .find(|&i| data[i..i + 4] == sync)
        .unwrap();
    data[at] ^= 0xff;
    let mut channels = 0;
    let decoded = each_block(&data, None, &Limits::default(), |audio, speakers| {
        assert!(matches!(audio, Audio::Float(_)));
        channels = speakers.len();
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!((decoded.damaged, channels), (1, 7));
    let clean = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pieria-dts/tests/files/ext-xch.dts"),
    )
    .unwrap();
    let decoded = each_block(&clean, None, &Limits::default(), |_, _| {
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(decoded.damaged, 0);
}
