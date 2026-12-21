//! The speakers of Blu-ray LPCM, and of AAC whose program configuration places its channels,
//! checked against the layouts ffprobe named for the same committed files
//! (`layouts-ffprobe.txt`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

#[allow(dead_code, reason = "layouts need no common::video")]
mod common;

use common::{audio, report};
use pieria_probe::speakers::{C, CS, L, LC, LFE1, LFE2, LS, LSR, LSS, R, RC, RS, RSR, RSS};

/// The channels of ffmpeg's layout `name`, as `ffmpeg -layouts` lists them.
fn channels(name: &str) -> &str {
    match name {
        "mono" => "FC",
        "stereo" => "FL+FR",
        "2.1" => "FL+FR+LFE",
        "3.0" => "FL+FR+FC",
        "4.0" => "FL+FR+FC+BC",
        "quad" => "FL+FR+BL+BR",
        "quad(side)" => "FL+FR+SL+SR",
        "5.0(side)" => "FL+FR+FC+SL+SR",
        "5.1(side)" => "FL+FR+FC+LFE+SL+SR",
        "hexagonal" => "FL+FR+FC+BL+BR+BC",
        "6.1(back)" => "FL+FR+FC+LFE+BL+BR+BC",
        "7.0" => "FL+FR+FC+BL+BR+SL+SR",
        "7.1" => "FL+FR+FC+LFE+BL+BR+SL+SR",
        "7.1(wide)" => "FL+FR+FC+LFE+BL+BR+FLC+FRC",
        "octagonal" => "FL+FR+FC+BL+BR+BC+SL+SR",
        // An order without a name: `10 channels (FL+FR+...)`.
        _ => name.split_once('(').unwrap().1.trim_end_matches(')'),
    }
}

/// The mask of `channels`: a back or side pair alone is the surrounds, and where both come the
/// back pair is the rear surrounds (`docs/observations/channel-layouts.md`).
fn mask(channels: &str) -> u32 {
    let named: Vec<&str> = channels.split('+').collect();
    let both = named.contains(&"BL") && named.contains(&"SL");
    named.iter().fold(0, |mask, name| {
        mask | match *name {
            "FL" => L,
            "FR" => R,
            "FC" => C,
            "LFE" => LFE1,
            "LFE2" => LFE2,
            "BC" => CS,
            "FLC" => LC,
            "FRC" => RC,
            "BL" if both => LSR,
            "BR" if both => RSR,
            "SL" if both => LSS,
            "SR" if both => RSS,
            "BL" | "SL" => LS,
            "BR" | "SR" => RS,
            other => panic!("{other}"),
        }
    })
}

#[test]
fn gives_the_speakers_of_ffprobes_layouts() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/layouts-ffprobe.txt");
    let (mut file, mut checked) = (String::new(), 0);
    let mut described = None;
    for line in std::fs::read_to_string(path).unwrap().lines() {
        if let Some((crate_name, name)) = line.split_once('/') {
            described = Some(report(crate_name, name));
            file = line.to_owned();
            continue;
        }
        let mut fields = line.splitn(3, ' ');
        let index: usize = fields.next().unwrap().parse().unwrap();
        let count: u32 = fields.next().unwrap().parse().unwrap();
        let layout = fields.next().unwrap();
        let a = audio(described.as_ref().unwrap(), index);
        assert_eq!(a.channels, Some(count), "{file} {index}");
        assert_eq!(
            a.speakers,
            Some(mask(channels(layout))),
            "{file} {index} {layout}"
        );
        assert_eq!(a.speakers.unwrap().count_ones(), count, "{file} {index}");
        checked += 1;
    }
    assert_eq!(checked, 23);
}
