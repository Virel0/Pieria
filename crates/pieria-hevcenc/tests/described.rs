//! What a stream says of its pictures' samples reads back as it was given, and changes nothing else.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{decoded, moving};
use pieria_core::{Error, Limits, Threads};
use pieria_headers::hdr::{ContentLight, sei_light};
use pieria_headers::hevc::parse_sequence;
use pieria_headers::nal::annex_b;
use pieria_hevcenc::{Chroma, Coded, Described, Mastering, Rate, Settings, encode};

const DISPLAY: Mastering = Mastering {
    primaries: [[13_250, 34_500], [7_500, 3_000], [34_000, 16_000]],
    white: [15_635, 16_450],
    luminance: [10_000_000, 50],
};

const HDR10: Described = Described {
    colour: Some([9, 16, 9]),
    full_range: false,
    siting: Some(2),
    mastering: Some(DISPLAY),
    content_light: Some([1_000, 400]),
};

/// Eight pictures of 10 bits, the fifth a key one too, in a stream that says `described`.
fn coded(described: Option<Described>) -> Vec<Coded> {
    let settings = Settings {
        width: 64,
        height: 48,
        bit_depth: 10,
        frame_rate: (24_000, 1_001),
        rate: Rate::Quantiser(30),
        between: 3,
        reconstruction: false,
        sample_aspect_ratio: Some([4, 3]),
    };
    let raw = moving("parts", [64, 48], 10, 8);
    encode(settings, Threads::new(2), &Limits::default(), |encoder| {
        described.map_or(Ok(()), |d| encoder.describe(d))?;
        for (n, picture) in raw.chunks(64 * 48 * 3).enumerate() {
            encoder.push_packed(picture, Chroma::Pairs, n == 4)?;
        }
        encoder.finish()?;
        Ok(std::iter::from_fn(|| encoder.take()).collect())
    })
    .unwrap()
}

/// The units of a picture of `kind`.
fn units(picture: &Coded, kind: impl Fn(u8) -> bool) -> Vec<Vec<u8>> {
    let units = annex_b(&picture.data).into_iter();
    units
        .filter(|u| kind(u[0] >> 1))
        .map(<[u8]>::to_vec)
        .collect()
}

#[test]
fn hdr10_is_said_at_every_key_picture() {
    let coded = coded(Some(HDR10));
    assert_eq!(coded.iter().filter(|c| c.key).count(), 2);
    for picture in &coded {
        let kinds: Vec<u8> = annex_b(&picture.data).iter().map(|u| u[0] >> 1).collect();
        if !picture.key {
            assert_eq!(kinds.len(), 1);
            continue;
        }
        assert_eq!(kinds[..5], [32, 33, 34, 39, 39]);
        assert_eq!(kinds.len(), 6);
        let sps = parse_sequence(&units(picture, |k| k == 33)[0], &Limits::default()).unwrap();
        let vui = sps.vui.unwrap();
        let colour = vui.colour().unwrap();
        let codes = (colour.primaries, colour.transfer, colour.matrix);
        assert_eq!((codes, colour.full_range), ((9, 16, 9), false));
        assert_eq!(vui.chroma_sample_loc, Some((2, 2)));
        // What comes after them is where it was.
        let timing = vui.timing.unwrap();
        assert_eq!(
            (timing.num_units_in_tick, timing.time_scale),
            (1_001, 24_000)
        );
        assert_eq!(vui.aspect_ratio, Some((255, 4, 3)));
        let light = units(picture, |k| k == 39);
        let display = sei_light(&light[0][2..]).mastering.unwrap();
        assert_eq!(
            (display.primaries, display.white),
            (DISPLAY.primaries, DISPLAY.white)
        );
        let luminance = [display.max_luminance, display.min_luminance];
        assert_eq!(luminance, DISPLAY.luminance.map(u64::from));
        let content = ContentLight {
            max_cll: 1_000,
            max_fall: 400,
        };
        assert_eq!(sei_light(&light[1][2..]).content, Some(content));
    }
    let stream = |coded: &[Coded]| {
        coded
            .iter()
            .flat_map(|c| c.data.clone())
            .collect::<Vec<u8>>()
    };
    assert_eq!(decoded(&stream(&coded)).len(), 8);
}

#[test]
fn what_is_said_changes_no_picture() {
    let slices = |coded: Vec<Coded>| -> Vec<Vec<u8>> {
        coded.iter().flat_map(|c| units(c, |k| k < 32)).collect()
    };
    let none = coded(None);
    // Said of nothing, a stream is what it is without.
    assert_eq!(coded(Some(Described::default())), none);
    assert_eq!(slices(coded(Some(HDR10))), slices(none));
}

#[test]
fn each_part_is_said_alone() {
    let said = |described| {
        let coded = coded(Some(described));
        let sps = &units(&coded[0], |k| k == 33)[0];
        let vui = parse_sequence(sps, &Limits::default())
            .unwrap()
            .vui
            .unwrap();
        (vui, units(&coded[0], |k| k == 39).len())
    };
    let none = Described::default();
    let (vui, messages) = said(none);
    assert_eq!(
        (vui.signal, vui.chroma_sample_loc, messages),
        (None, None, 0)
    );
    let (vui, _) = said(Described {
        full_range: true,
        ..none
    });
    let signal = vui.signal.unwrap();
    assert!(signal.video_full_range && signal.colour_description.is_none());
    let (vui, _) = said(Described {
        siting: Some(0),
        ..none
    });
    assert_eq!((vui.signal, vui.chroma_sample_loc), (None, Some((0, 0))));
    let (vui, messages) = said(Described {
        content_light: Some([0, 255]),
        ..none
    });
    assert_eq!((vui.signal, messages), (None, 1));
}

#[test]
fn what_cant_be_said_is_refused() {
    let settings = Settings {
        width: 16,
        height: 16,
        bit_depth: 8,
        frame_rate: (24, 1),
        rate: Rate::Quantiser(30),
        between: 0,
        reconstruction: false,
        sample_aspect_ratio: None,
    };
    encode(settings, Threads::ONE, &Limits::default(), |encoder| {
        let refused = |r: Result<(), Error>| matches!(r, Err(Error::Invalid { .. }));
        let none = Described::default();
        assert!(refused(encoder.describe(Described {
            colour: Some([1, 1, 0]),
            ..none
        })));
        assert!(refused(encoder.describe(Described {
            siting: Some(6),
            ..none
        })));
        encoder.push_packed(&[128; 384], Chroma::Pairs, false)?;
        assert!(refused(encoder.describe(none)));
        Ok(())
    })
    .unwrap();
}
