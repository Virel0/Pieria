//! What an H.265 stream from the processor's encoder says of its pictures: colours, siting and light.

use pieria_headers::hdr::{ContentLight, HdrLight, Mastering, sei_light};
use pieria_headers::hevc::parse_sequence;

use super::*;

/// What a key picture says: its colour codes and whether its range is full, where chroma lies, and
/// its light.
type Says = (Option<([u8; 3], bool)>, Option<u8>, HdrLight);

/// What `picture`, a key one, says.
fn says(picture: &Coded) -> Says {
    let sps = picture.units.iter().find(|u| u[0] >> 1 == 33).unwrap();
    let vui = parse_sequence(sps, &Limits::default())
        .unwrap()
        .vui
        .unwrap();
    let colour = vui
        .colour()
        .map(|c| ([c.primaries, c.transfer, c.matrix], c.full_range));
    let mut light = HdrLight::default();
    for message in picture.units.iter().filter(|u| u[0] >> 1 == 39) {
        let own = sei_light(&message[2..]);
        light.mastering = light.mastering.or(own.mastering);
        light.content = light.content.or(own.content);
    }
    (colour, vui.chroma_sample_loc.map(|s| s.0), light)
}

/// What each segment of `input`, put out with `extra`, says at its start, which is the same.
fn output_says(input: &str, extra: &str) -> Says {
    let name = format!("h265-says-{input}{extra}").replace([' ', '/', '.'], "");
    let extra = format!("--codec h265 --format ts --qp 40 {extra}");
    let (dir, done) = run(&name, input, &extra);
    let segments = done.unwrap().segments;
    let first = if extra.contains("--from 1") { 1 } else { 0 };
    let mut all: Vec<Says> = (first..first + segments)
        .map(|n| says(&segment(&dir, n as usize)[0]))
        .collect();
    let _ = std::fs::remove_dir_all(dir);
    all.dedup();
    assert_eq!(all.len(), 1, "{input}");
    all.remove(0)
}

/// A display of `primaries`, green first, its white D65, lit from `luminance`'s second to its first
/// in 0.0001 cd/m2.
fn display(primaries: [[u16; 2]; 3], [max, min]: [u64; 2]) -> Option<Mastering> {
    Some(Mastering {
        primaries,
        white: [15_635, 16_450],
        max_luminance: max,
        min_luminance: min,
    })
}

const P3: [[u16; 2]; 3] = [[13_250, 34_500], [7_500, 3_000], [34_000, 16_000]];

fn content(max_cll: u16, max_fall: u16) -> Option<ContentLight> {
    Some(ContentLight { max_cll, max_fall })
}

#[test]
fn hdr10_is_kept_while_the_pictures_stay_hdr() {
    let light = HdrLight {
        mastering: display(P3, [10_000_000, 50]),
        content: content(600, 200),
        ..HdrLight::default()
    };
    let kept = (Some(([9, 16, 9], false)), None, light);
    for extra in [
        "--starts 0,170000000",
        "--starts 0,170000000 --from 1",
        "--starts 0 --height 72",
    ] {
        assert_eq!(output_says(PQ, extra), kept, "{extra}");
    }
    // Tone-mapped, they are BT.709's, and nothing is left of the display they were made on.
    let sdr = (Some(([1, 1, 1], false)), None, HdrLight::default());
    assert_eq!(output_says(PQ, "--starts 0 --tonemap sdr"), sdr);
}

#[test]
fn light_comes_from_the_container_where_the_stream_has_none() {
    let hdr = Some(([9, 16, 9], false));
    let light = HdrLight {
        mastering: display(P3, [10_000_000, 1]),
        content: content(1_000, 400),
        ..HdrLight::default()
    };
    for input in [
        "../../../pieria-mkv/tests/files/hevc-mastering.mkv",
        "../../../pieria-remux/tests/files/hevc-hdr.mp4",
    ] {
        assert_eq!(output_says(input, "--starts 0"), (hdr, Some(2), light));
    }
}

#[test]
fn hlg_plain_and_full_range_sources_are_said_as_they_are() {
    let none = HdrLight::default();
    let hlg = output_says("hevc-hlg-128x96.mkv", "--starts 0");
    assert_eq!(hlg, (Some(([9, 18, 9], false)), None, none));
    for input in [PYRAMID, TEN] {
        assert_eq!(output_says(input, "--starts 0"), (None, None, none));
    }
    for (input, colour) in [
        ("av1-full-range.mkv", ([1, 1, 1], true)),
        ("av1-hdr10.mp4", ([9, 16, 9], false)),
    ] {
        let input = format!("../../../pieria-headers/tests/files/{input}");
        assert_eq!(
            output_says(&input, "--starts 0"),
            (Some(colour), None, none)
        );
    }
}
