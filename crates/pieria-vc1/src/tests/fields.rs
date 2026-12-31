//! The decoder on streams of interlaced field pictures the tests write: as the parent
//! module's, each stream's pictures are compared with a checksum of what ffmpeg's decoder
//! gave for it, but for the streams in [`STANDARD_ONLY`].

use pieria_headers::vc1::{FrameCoding, PictureType, Profile};

use super::run;
use crate::synth::Config;

use PictureType::{B, Bi, I, P};

/// The streams: each a name and what it is made with. Every one has frames of each pair of
/// field types.
pub(super) fn streams() -> Vec<(String, Config, Vec<PictureType>)> {
    let base = Config {
        interlace: true,
        fcm: FrameCoding::FieldInterlace,
        ..Config::new(Profile::Advanced, (96, 96), 5)
    };
    type Tool = (&'static str, fn(&mut Config));
    let tools: [Tool; 23] = [
        ("plain", |_| {}),
        ("loop-filter", |c| c.loop_filter = true),
        ("transforms", |c| c.vstransform = true),
        ("long-vectors", |c| c.extended_mv = true),
        ("long-differences", |c| {
            (c.extended_mv, c.extended_dmv) = (true, true);
        }),
        ("dquant-1", |c| c.dquant = 1),
        ("dquant-2", |c| c.dquant = 2),
        ("overlap", |c| c.overlap = true),
        ("overlap-coarse", |c| (c.overlap, c.pqindex) = (true, 20)),
        ("quantizer-1", |c| c.quantizer = 1),
        ("quantizer-2", |c| c.quantizer = 2),
        ("fast-chroma", |c| c.fast_uv_mc = true),
        ("distance", |c| c.refdist = true),
        ("bottom-first", |c| {
            (c.pulldown, c.seed) = (true, c.seed | 1)
        }),
        ("top-first", |c| (c.pulldown, c.seed) = (true, c.seed & !1)),
        ("slices", |c| {
            (c.slices, c.loop_filter, c.overlap) = (true, true, true)
        }),
        ("slices-headers", |c| {
            (c.slices, c.repeat_headers) = (true, true)
        }),
        ("range-map", |c| c.range_map = [Some(3), Some(5)]),
        ("odd-size", |c| (c.size, c.loop_filter) = ((90, 58), true)),
        ("odd-rows", |c| (c.size, c.loop_filter) = ((80, 72), true)),
        ("among-frames", |c| {
            (c.mix, c.loop_filter, c.seed) = (true, true, c.seed + 11)
        }),
        ("among-frames-bottom-first", |c| {
            (c.mix, c.pulldown, c.seed) = (true, true, (c.seed + 40) | 1);
        }),
        ("all", |c| {
            (c.loop_filter, c.vstransform, c.extended_mv) = (true, true, true);
            (c.dquant, c.overlap, c.quantizer) = (1, true, 3);
            (c.refdist, c.extended_dmv, c.slices) = (true, true, true);
        }),
    ];
    let pictures = vec![I, P, B, B, P, B, P, Bi, I, P, B, P, P, B, B];
    let mut all = Vec::new();
    for (n, (tool, set)) in tools.iter().enumerate() {
        let mut c = base.clone();
        c.seed = c.seed * 100 + n as u64 * 2;
        set(&mut c);
        all.push((format!("fields-{tool}"), c, pictures.clone()));
    }
    all
}

/// What each stream's pictures hash to.
const EXPECTED: &[(&str, u64)] = &[
    ("fields-plain", 0xB2D662A1CBDBEAC1),
    ("fields-loop-filter", 0xD229016F0E833D06),
    ("fields-transforms", 0xACEA9E8AA210A7D1),
    ("fields-long-vectors", 0x2F28892820AE5A61),
    ("fields-long-differences", 0xFF3D2D6D45BE4240),
    ("fields-dquant-1", 0x818AE69D21515541),
    ("fields-dquant-2", 0x61FB42732FB7A224),
    ("fields-overlap", 0x7F31E5059A6A0A22),
    ("fields-overlap-coarse", 0xB0EFBFA54B2CF0C2),
    ("fields-quantizer-1", 0x6DC2D7967F466AC8),
    ("fields-quantizer-2", 0xC90017B9D07DA324),
    ("fields-fast-chroma", 0x5571016F0378C5E5),
    ("fields-distance", 0x2058EBF418CAAF9C),
    ("fields-bottom-first", 0x78083016BBB3D4F5),
    ("fields-top-first", 0xB64DF3D20DADAAFD),
    ("fields-slices", 0xCF86CCA37333BC97),
    ("fields-slices-headers", 0x481C660D4F8F298E),
    ("fields-range-map", 0x6E29346C80F451BE),
    ("fields-odd-size", 0xA067C4F3A5EE35AA),
    ("fields-odd-rows", 0x4BBB15B177BA4782),
    ("fields-among-frames", 0xD0DB363620E0F397),
    ("fields-among-frames-bottom-first", 0x346B279B2521ECB8),
    ("fields-all", 0x1AE11395E384CB4D),
];

/// The streams ffmpeg's decoder gave other pictures for
/// (`docs/observations/vc1-cpu-decode.md`).
const STANDARD_ONLY: &[&str] = &[
    "fields-dquant-2",
    "fields-fast-chroma",
    "fields-slices-headers",
    "fields-range-map",
    "fields-odd-size",
];

#[test]
fn written_field_streams_decode_as_recorded() {
    for (name, config, pictures) in streams() {
        let name = name.as_str();
        let hash = run(name, &config, &pictures);
        if std::env::var_os("VC1_SYNTH_PRINT").is_some() {
            continue;
        }
        let expected = EXPECTED.iter().find(|e| e.0 == name).map(|e| e.1);
        assert_eq!(Some(hash), expected, "{name}");
    }
    let names: Vec<String> = streams().into_iter().map(|s| s.0).collect();
    assert!(STANDARD_ONLY.iter().all(|n| names.iter().any(|m| m == n)));
    assert_eq!(names.len(), EXPECTED.len());
}

/// A stream of field pictures with every tool, for the tests of damage.
fn every_tool() -> Vec<Vec<u8>> {
    let (_, config, pictures) = streams().into_iter().find(|s| s.0 == "fields-all").unwrap();
    crate::synth::stream(&config, &pictures)
}

#[test]
fn a_frame_without_its_second_field_is_concealed() {
    let mut units = every_tool();
    // The first field start code's unit goes missing.
    let second = units.iter().position(|u| u[0] == 0x0C).unwrap();
    units.remove(second);
    let (_, kinds, stats) = super::decode("no-second-field", &units, 1);
    assert_eq!(kinds.len(), 15, "every frame still comes out");
    assert!(stats.damaged_slices >= 1);
    // A field of 96 by 48 samples is 18 macroblocks.
    assert!(stats.concealed >= 18);
    assert_eq!(super::decode("no-second-field", &units, 3).2, stats);
}

#[test]
fn a_cut_field_is_concealed_and_decoding_goes_on() {
    let mut units = every_tool();
    let second = units.iter().position(|u| u[0] == 0x0C).unwrap();
    let cut = units[second].len() / 2;
    units[second].truncate(cut);
    let one = super::decode("cut-field", &units, 1);
    assert_eq!(one.1.len(), 15);
    assert!(one.2.damaged_slices >= 1 && one.2.concealed > 0);
    assert_eq!(one, super::decode("cut-field", &units, 3));
}

#[test]
fn noise_in_field_pictures_is_survived() {
    let mut rng = crate::synth::Rng::new(6);
    for round in 0..150 {
        let mut units = every_tool();
        for _ in 0..1 + round % 7 {
            let u = rng.below(units.len() as u32) as usize;
            if units[u].len() > 1 {
                let at = 1 + rng.below(units[u].len() as u32 - 1) as usize;
                units[u][at] ^= 1 << rng.below(8);
            }
        }
        let one = super::decode("noise", &units, 1);
        assert!(one.1.len() <= 15);
        assert_eq!(one, super::decode("noise", &units, 3), "round {round}");
    }
}

#[test]
fn field_frames_count_two_pictures_and_say_how_they_were_coded() {
    let (_, config, pictures) = streams()
        .into_iter()
        .find(|s| s.0 == "fields-bottom-first")
        .unwrap();
    let units = crate::synth::stream(&config, &pictures);
    let mut seen = Vec::new();
    let mut d = crate::Decoder::new(pieria_core::Limits::default());
    let mut sink = |p: &crate::Picture<'_>| seen.push((p.coding, p.top_field_first));
    units.iter().for_each(|u| d.push(u, &mut sink).unwrap());
    d.finish(&mut sink).unwrap();
    assert_eq!(d.stats().pictures, 30);
    assert_eq!(d.stats().frames, 15);
    assert!(
        seen.iter()
            .all(|s| *s == (FrameCoding::FieldInterlace, false))
    );
}
