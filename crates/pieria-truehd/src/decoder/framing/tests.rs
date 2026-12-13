#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

//! The rules of an access unit's framing, on crafted units. ffmpeg decodes the clean ones as
//! Pieria does; it refuses a restart flag that disagrees with the unit's sync too.

use pieria_core::Error;

use crate::craft::{self, Bits, Restart, Sync};
use crate::decoder::Decoder;

/// Decodes `units` in turn: each one's samples, planar, or its error.
fn decode(units: &[Vec<u8>]) -> Vec<Result<Vec<i32>, Error>> {
    let mut decoder = Decoder::new();
    units
        .iter()
        .map(|u| Ok(decoder.decode(u)?.0.block.samples.to_vec()))
        .collect()
}

/// A segment: a restart header for channels `min` to `max` if `restart`, a header with no
/// fields if `header`, and 8 samples of each channel, its value plus 2^23 at 24 bits.
fn segment(restart: Option<(u64, u64)>, header: bool) -> Bits {
    let mut seg = match restart {
        Some((min_channel, max_channel)) => craft::restart(Restart {
            min_channel,
            max_channel,
            ..Restart::default()
        }),
        None => {
            let mut b = Bits::default();
            b.flag(header);
            if header {
                b.flag(false);
            }
            b
        }
    };
    let (min, max) = restart.unwrap_or((0, 1));
    if restart.is_some() || header {
        seg.text("0 0 0 0 0");
        for _ in min..=max {
            seg.flag(false);
        }
    }
    for i in 0..8 {
        for ch in min..=max {
            seg.put((1 << 23) + 10 * ch + i, 24);
        }
    }
    seg.flag(true);
    seg
}

fn stereo(restart: bool) -> Bits {
    segment(restart.then_some((0, 1)), false)
}

#[test]
fn a_segment_without_a_crc_is_refused() {
    let unit = craft::units_with(&[stereo(true)], Some(craft::major_sync(2)), false, false);
    assert!(matches!(decode(&[unit])[0], Err(Error::Invalid { .. })));
}

#[test]
fn restart_headers_come_with_major_syncs_and_only_with_them() {
    let major = || Some(craft::major_sync(2));
    let good = craft::units_of(&[stereo(true)], major());
    let minor = craft::units_of(&[stereo(false)], None);
    assert!(
        decode(&[good.clone(), minor.clone()])
            .iter()
            .all(Result::is_ok)
    );
    // The directory's flag says otherwise.
    let flagged = craft::units_with(&[stereo(true)], major(), true, true);
    let unflagged = craft::units_with(&[stereo(false)], None, false, true);
    // A major sync whose segment has no restart header; a minor one whose segment has one.
    let bare = craft::units_of(&[segment(None, true)], major());
    let extra = craft::units_with(&[stereo(true)], None, true, true);
    for (name, units) in [
        ("flagged", vec![flagged]),
        ("unflagged", vec![good.clone(), unflagged]),
        ("bare", vec![good.clone(), bare]),
        ("extra", vec![good.clone(), extra]),
    ] {
        let got = decode(&units);
        let last = got.last().unwrap();
        assert!(
            matches!(last, Err(Error::Invalid { .. })),
            "{name}: {last:?}"
        );
    }
}

#[test]
fn a_restart_header_after_a_segments_first_block_is_refused() {
    let mut seg = craft::restart(Restart::default());
    seg.text("0 0 0 0 0  0 0");
    for i in 0..8 {
        seg.put((1 << 23) + i, 24).put(1 << 23, 24);
    }
    seg.flag(false).append(&craft::restart(Restart::default()));
    seg.text("0 0 0 0 0  0 0");
    for i in 0..8 {
        seg.put((1 << 23) + i, 24).put(1 << 23, 24);
    }
    seg.flag(true);
    let got = decode(&[craft::unit(&seg, true)]);
    assert!(matches!(got[0], Err(Error::Unsupported { .. })), "{got:?}");
}

#[test]
fn substreams_code_the_channels_they_were_seen_to_code() {
    let six = |first: (u64, u64), second: (u64, u64)| {
        let segments = [segment(Some(first), false), segment(Some(second), false)];
        decode(&[craft::units_of(&segments, Some(Sync::six().bytes()))])
    };
    // Channels 0 and 1, then 2 to 5, as ffmpeg's encoder writes 5.1: decoded.
    let got = six((0, 1), (2, 5));
    let expected: Vec<i32> = (0..6)
        .flat_map(|ch| (0..8).map(move |i| 10 * ch + i))
        .collect();
    assert_eq!(got[0].as_ref().unwrap(), &expected);
    // Channels 0 to 2, then 3 to 5; or a gap at channel 2: never observed.
    for (first, second) in [((0, 2), (3, 5)), ((0, 1), (3, 5))] {
        let got = six(first, second);
        assert!(matches!(got[0], Err(Error::Unsupported { .. })), "{got:?}");
    }
}
