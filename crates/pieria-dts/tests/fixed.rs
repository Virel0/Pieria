//! The core decoded in fixed point (`FixedDecoder`) against ffmpeg's integer decode of the same
//! core frames, which `tests/files/xll.py` stored beside the streams coded over them.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_dts::{Core, FixedDecoder, Lossless, lossless_data};

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Samples per frame in these streams.
const FRAME: usize = 512;

/// ffmpeg's decode of the cores: planar per frame, in the order C, L, R, LFE1, Lss, Rss.
fn stored(name: &str) -> Vec<i32> {
    bytes(&name.replace(".dtshd", ".s32"))
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| i32::from_le_bytes(*c))
        .collect()
}

#[test]
fn the_fixed_point_core_is_ffmpegs() {
    for name in ["xll-core.dtshd", "xll-core16.dtshd"] {
        let data = bytes(name);
        let want = stored(name);
        let mut decoder = FixedDecoder::default();
        let (mut at, mut frame) = (0, 0);
        while at < data.len() {
            let found = lossless_data(&data[at..]).unwrap().unwrap();
            let core = decoder.decode(&data[at..]).unwrap();
            // C, L, R, Ls, Rs, LFE1: the core's surrounds are the stored side surrounds.
            assert_eq!(core.speakers, 0x3F, "{name}");
            assert_eq!(core.len, FRAME, "{name}");
            let want = &want[frame * 6 * FRAME..(frame + 1) * 6 * FRAME];
            for (c, s) in [0, 1, 2, 4, 5, 3].into_iter().enumerate() {
                let got = &core.samples[c * FRAME..(c + 1) * FRAME];
                assert_eq!(
                    got,
                    &want[s * FRAME..(s + 1) * FRAME],
                    "{name} frame {frame} channel {c}"
                );
            }
            at += found.size;
            frame += 1;
        }
        assert_eq!(frame, 3, "{name}");
    }
}

#[test]
fn lossless_channels_over_the_core_take_the_fixed_point_core() {
    for name in ["xll-core.dtshd", "xll-core16.dtshd"] {
        let data = bytes(name);
        let want = stored(name);
        let (mut fixed, mut with_fixed, mut with_stored) = (
            FixedDecoder::default(),
            Lossless::default(),
            Lossless::default(),
        );
        let (mut at, mut frame) = (0, 0);
        while at < data.len() {
            let found = lossless_data(&data[at..]).unwrap().unwrap();
            let core = fixed.decode(&data[at..]).unwrap();
            let core = Core {
                mask: core.speakers,
                len: core.len,
                samples: core.samples,
            };
            let got = with_fixed.decode(found.xll, true, Some(core)).unwrap();
            let stored = Core {
                mask: 0x627,
                len: FRAME,
                samples: &want[frame * 6 * FRAME..(frame + 1) * 6 * FRAME],
            };
            let expected = with_stored.decode(found.xll, true, Some(stored)).unwrap();
            assert_eq!(got, expected, "{name} frame {frame}");
            at += found.size;
            frame += 1;
        }
    }
}

/// Each frame of a core stream, as the fixed-point decoder gives it, or its error.
fn frames(data: &[u8], skip: Option<usize>) -> Vec<Result<Vec<i32>, pieria_core::Error>> {
    let mut decoder = FixedDecoder::default();
    let mut out = Vec::new();
    let mut at = 0;
    while at + 4 <= data.len() {
        let size = pieria_headers::dts::parse_core(&data[at..]).unwrap().size;
        let frame = if skip == Some(out.len()) {
            // A damaged frame: cut short.
            decoder
                .decode(&data[at..at + 16])
                .map(|f| f.samples.to_vec())
        } else {
            decoder.decode(&data[at..]).map(|f| f.samples.to_vec())
        };
        out.push(frame);
        at += size;
    }
    out
}

#[test]
fn after_a_missed_frame_the_core_is_refused_until_its_state_is_rebuilt() {
    // (stream, whether its state is rebuilt within the frames after the third): ADPCM carried
    // from frame to frame keeps the missed frame's mark on every one after it in adpcm.dts.
    for (name, rebuilt) in [
        ("5.1-768.dts", true),
        ("stereo-48k.dts", true),
        ("adpcm.dts", false),
    ] {
        let data = bytes(name);
        let whole = frames(&data, None);
        assert!(whole.iter().all(Result::is_ok), "{name}");
        let skipped = frames(&data, Some(2));
        assert_eq!(skipped[..2], whole[..2], "{name}");
        // The frame after the missed one is refused, as its filter banks are a frame behind.
        assert!(
            matches!(skipped[3], Err(pieria_core::Error::Unsupported { .. })),
            "{name}"
        );
        for (f, (got, want)) in skipped.iter().zip(&whole).enumerate().skip(3) {
            match got {
                Ok(samples) => assert_eq!(samples, want.as_ref().unwrap(), "{name} frame {f}"),
                Err(e) => assert!(matches!(e, pieria_core::Error::Unsupported { .. }), "{e:?}"),
            }
        }
        assert_eq!(skipped.last().unwrap().is_ok(), rebuilt, "{name}");
    }
}
