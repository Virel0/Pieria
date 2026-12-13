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

/// How a frame is damaged in [`frames`].
#[derive(Clone, Copy, PartialEq)]
enum Damage {
    /// Cut short before its header ends.
    Cut,
    /// Its second half zeroed, past its header.
    Zeroed,
}

/// Each frame of a core stream, as the fixed-point decoder gives it, or its error; frame
/// `skip` damaged as `damage` says.
fn frames(data: &[u8], skip: Option<(usize, Damage)>) -> Vec<Result<Vec<i32>, pieria_core::Error>> {
    let mut decoder = FixedDecoder::default();
    let mut out = Vec::new();
    let mut at = 0;
    while at + 4 <= data.len() {
        let size = pieria_headers::dts::parse_core(&data[at..]).unwrap().size;
        let frame = match skip {
            Some((f, damage)) if f == out.len() => {
                let mut damaged = data[at..at + size].to_vec();
                if damage == Damage::Cut {
                    damaged.truncate(16);
                } else {
                    damaged[size / 2..].fill(0);
                }
                decoder.decode(&damaged).map(|f| f.samples.to_vec())
            }
            _ => decoder.decode(&data[at..]).map(|f| f.samples.to_vec()),
        };
        out.push(frame);
        at += size;
    }
    out
}

/// Checks that after damaged frame `skip`, each frame is held back as damage or given right,
/// the next one held back.
fn held_back_then_right(
    name: &str,
    whole: &[Result<Vec<i32>, pieria_core::Error>],
    damaged: &[Result<Vec<i32>, pieria_core::Error>],
    skip: usize,
) {
    assert_eq!(damaged[..skip], whole[..skip], "{name}");
    assert!(damaged[skip].is_err(), "{name}");
    assert!(
        matches!(damaged[skip + 1], Err(pieria_core::Error::Invalid { .. })),
        "{name}: {:?}",
        damaged[skip + 1].as_ref().err()
    );
    for (f, (got, want)) in damaged.iter().zip(whole).enumerate().skip(skip + 1) {
        match got {
            Ok(samples) => assert_eq!(samples, want.as_ref().unwrap(), "{name} frame {f}"),
            Err(e) => assert!(matches!(e, pieria_core::Error::Invalid { .. }), "{e:?}"),
        }
    }
}

#[test]
fn after_a_missed_frame_the_core_is_held_back_until_its_state_is_rebuilt() {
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
        let damaged = frames(&data, Some((2, Damage::Cut)));
        held_back_then_right(name, &whole, &damaged, 2);
        assert_eq!(damaged.last().unwrap().is_ok(), rebuilt, "{name}");
    }
}

#[test]
fn a_damaged_first_frame_starts_the_rebuild_too() {
    let data = bytes("5.1-768.dts");
    let whole = frames(&data, None);
    let damaged = frames(&data, Some((0, Damage::Zeroed)));
    held_back_then_right("5.1-768.dts", &whole, &damaged, 0);
    assert!(damaged.last().unwrap().is_ok());
}

#[test]
fn a_core_not_rebuilt_within_a_second_is_refused() {
    // adpcm.dts's ADPCM carries from frame to frame unbroken: repeated past a second of
    // frames, its rebuild never ends, and the decoder gives up on the stream.
    let once = bytes("adpcm.dts");
    let data: Vec<u8> = once.iter().copied().cycle().take(once.len() * 12).collect();
    let damaged = frames(&data, Some((2, Damage::Cut)));
    let held = damaged[3..]
        .iter()
        .take_while(|f| matches!(f, Err(pieria_core::Error::Invalid { .. })))
        .count();
    // 512 samples a frame at 48 kHz: 94 frames a second.
    assert!((90..100).contains(&held), "{held}");
    assert!(matches!(
        damaged.last().unwrap(),
        Err(pieria_core::Error::Unsupported { .. })
    ));
}

#[test]
fn cores_with_extensions_are_refused() {
    // EXT_AUDIO, bit 83 of a core frame, with EXT_AUDIO_ID 0: XCH, a 6.1 core's extra channel.
    let mut data = bytes("5.1-768.dts");
    data[10] |= 0x10;
    assert_eq!(
        pieria_headers::dts::parse_core(&data).unwrap().extension,
        Some(0)
    );
    let e = FixedDecoder::default().decode(&data).unwrap_err();
    assert!(matches!(e, pieria_core::Error::Unsupported { .. }), "{e:?}");
}

#[test]
fn a_core_of_another_length_or_without_a_channel_is_refused() {
    let data = bytes("xll-core.dtshd");
    let found = lossless_data(&data).unwrap().unwrap();
    let want = stored("xll-core.dtshd");
    // Half the lossless frame's samples, as a 48 kHz core under 96 kHz lossless audio has.
    let short = Core {
        mask: 0x627,
        len: FRAME / 2,
        samples: &want[..6 * FRAME / 2],
    };
    // No Rss (bit 10), as a core whose extension codes it.
    let missing = Core {
        mask: 0x227,
        len: FRAME,
        samples: &want[..5 * FRAME],
    };
    for core in [short, missing] {
        let e = Lossless::default()
            .decode(found.xll, true, Some(core))
            .unwrap_err();
        assert!(matches!(e, pieria_core::Error::Unsupported { .. }), "{e:?}");
    }
}

#[test]
fn a_rebuild_restarted_by_every_frame_is_still_refused_within_a_second() {
    // A host saying a frame was missed before every one keeps restarting the rebuild: the
    // second's budget runs on regardless, so the stream is refused rather than held back
    // without end.
    let once = bytes("5.1-768.dts");
    let data: Vec<u8> = once.iter().copied().cycle().take(once.len() * 12).collect();
    let mut decoder = FixedDecoder::default();
    let mut results = Vec::new();
    let mut at = 0;
    while at + 4 <= data.len() {
        let size = pieria_headers::dts::parse_core(&data[at..]).unwrap().size;
        if at > 0 {
            decoder.missed();
        }
        results.push(decoder.decode(&data[at..]).map(|_| ()));
        at += size;
    }
    let refused = results
        .iter()
        .position(|r| matches!(r, Err(pieria_core::Error::Unsupported { .. })))
        .unwrap();
    assert!((90..100).contains(&refused), "{refused}");
}
