//! What an AV1 stream from the processor's encoder says of its pictures: colours, siting and light.

use pieria_headers::av1::parse_sequence;
use pieria_headers::hdr::{ContentLight, HdrLight, Mastering, av1_light};

use super::*;

/// What a key picture says: its colour codes, whether its range is full, where chroma lies, and its
/// light.
type Says = (Option<[u8; 3]>, bool, u8, HdrLight);

/// What `unit`, a key picture's, says.
fn says(unit: &Unit) -> Says {
    let obus = obus(&unit.data).unwrap();
    assert_eq!(obus[0].obu_type, OBU_SEQUENCE_HEADER);
    let c = parse_sequence(obus[0].payload).unwrap().color_config;
    let codes = [
        c.color_primaries,
        c.transfer_characteristics,
        c.matrix_coefficients,
    ];
    let mut light = HdrLight::default();
    for obu in &obus {
        let own = av1_light(obu.obu_type, obu.payload);
        light.mastering = light.mastering.or(own.mastering);
        light.content = light.content.or(own.content);
    }
    let colour = c.color_description_present.then_some(codes);
    (colour, c.color_range, c.chroma_sample_position, light)
}

/// What each segment of `input`, put out with `extra`, says at its start, which is the same.
fn output_says(input: &str, extra: &str) -> Says {
    let name = format!("av1-says-{input}{extra}").replace([' ', '/', '.'], "");
    let (dir, done) = run(&name, input, &format!("--codec av1 --qp 160 {extra}"));
    let segments = done.unwrap().segments;
    let first = u64::from(extra.contains("--from 1"));
    let mut all: Vec<Says> = (first..first + segments)
        .map(|n| says(&units(&dir, n as usize)[0]))
        .collect();
    let _ = std::fs::remove_dir_all(dir);
    all.dedup();
    assert_eq!(all.len(), 1, "{input}");
    all.remove(0)
}

/// P3's display, as H.265 messages give it, green first, and in AV1's order, red first.
const P3: [[u16; 2]; 3] = [[34_000, 16_000], [13_250, 34_500], [7_500, 3_000]];

fn light(min_luminance: u64, [max_cll, max_fall]: [u16; 2]) -> HdrLight {
    HdrLight {
        mastering: Some(Mastering {
            primaries: P3,
            white: [15_635, 16_450],
            max_luminance: 10_000_000,
            min_luminance,
        }),
        content: Some(ContentLight { max_cll, max_fall }),
        ..HdrLight::default()
    }
}

#[test]
fn hdr10_is_kept_in_av1_while_the_pictures_stay_hdr() {
    let kept = (Some([9, 16, 9]), false, 0, light(50, [600, 200]));
    for extra in [
        "--starts 0,170000000",
        "--starts 0,170000000 --from 1",
        "--starts 0 --height 72",
    ] {
        assert_eq!(output_says(PQ, extra), kept, "{extra}");
    }
    // Tone-mapped, they are BT.709's, and nothing is left of the display they were made on.
    let sdr = (Some([1, 1, 1]), false, 0, HdrLight::default());
    assert_eq!(output_says(PQ, "--starts 0 --tonemap sdr"), sdr);
}

#[test]
fn av1_light_comes_from_the_container_where_the_stream_has_none() {
    let input = "../../../pieria-mkv/tests/files/hevc-mastering.mkv";
    let said = output_says(input, "--starts 0");
    assert_eq!(said, (Some([9, 16, 9]), false, 2, light(1, [1_000, 400])));
}

#[test]
fn hlg_plain_and_full_range_sources_are_said_as_they_are_in_av1() {
    let none = HdrLight::default();
    let hlg = output_says("hevc-hlg-128x96.mkv", "--starts 0");
    assert_eq!(hlg, (Some([9, 18, 9]), false, 0, none));
    for input in [PYRAMID, TEN] {
        assert_eq!(output_says(input, "--starts 0"), (None, false, 0, none));
    }
    let full = "../../../pieria-headers/tests/files/av1-full-range.mkv";
    let said = output_says(full, "--starts 0");
    assert_eq!(said, (Some([1, 1, 1]), true, 0, none));
}
