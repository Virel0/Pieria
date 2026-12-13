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
