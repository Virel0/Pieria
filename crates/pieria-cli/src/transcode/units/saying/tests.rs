use pieria_headers::hdr::{ContentLight, Mastering, sei_light};
use pieria_headers::hevc::SignalType;
use pieria_headers::nal;
use pieria_hevcenc as h265;

use super::*;
use crate::transcode::units::{ParameterSets, Sample, samples, samples_saying};

/// The stream `name` of the crate `of`'s test files.
fn stream(of: &str, name: &str) -> Vec<u8> {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    std::fs::read(here.join(format!("../{of}/tests/files/{name}"))).unwrap()
}

/// HDR10 of a P3 display, its chroma at the top left.
fn hdr10() -> Described {
    Described {
        colour: Some([9, 16, 9]),
        full_range: false,
        siting: Some(2),
        mastering: Some(h265::Mastering {
            primaries: [[13_250, 34_500], [7_500, 3_000], [34_000, 16_000]],
            white: [15_635, 16_450],
            luminance: [10_000_000, 1],
        }),
        content_light: Some([1_000, 400]),
    }
}

/// `sample`'s units.
fn units(sample: &Sample) -> Vec<&[u8]> {
    nal::length_prefixed(&sample.data, 4).unwrap()
}

/// The sequence parameter sets of `stream`, whose type `kind` reads from a unit's first byte.
fn sequences(stream: &[u8], kind: fn(u8) -> bool) -> Vec<Vec<u8>> {
    let units = nal::annex_b(stream).into_iter().filter(|u| kind(u[0]));
    units.map(<[u8]>::to_vec).collect()
}

/// Descriptions of every kind of signal, full range and unknown codes among them.
fn signals() -> [Described; 5] {
    let of = |colour, full_range, siting| Described {
        colour,
        full_range,
        siting,
        ..Described::default()
    };
    [
        hdr10(),
        of(Some([1, 1, 1]), false, None),
        of(Some([2, 2, 5]), true, Some(5)),
        of(None, true, None),
        of(None, false, Some(1)),
    ]
}

#[test]
fn an_h265_set_says_it_and_all_else_as_before() {
    let limits = Limits::default();
    let mut without = 0;
    let names = [
        "hevc-main10-176x144.h265",
        "hevc-pyramid-176x144.h265",
        "hevc-scaling-176x144.h265",
        "hevc-slices-176x144.h265",
        "hevc-late-cra-176x144.h265",
    ];
    for (name, described) in names.iter().flat_map(|n| signals().map(|d| (n, d))) {
        let saying = Saying::of(VideoCodec::H265, &described).unwrap();
        for old in sequences(&stream("pieria-gpu", name), |b| b >> 1 == 33) {
            let mut kept = hevc::parse_sequence(&old, &limits).unwrap();
            // A set without usability information says it, and nothing else, from then on.
            for old in [old, bare_h265(&kept)] {
                let new = saying.sequence(VideoCodec::H265, &old).unwrap();
                let read = hevc::parse_sequence(&new, &limits).unwrap();
                kept = hevc::parse_sequence(&old, &limits).unwrap();
                without += u32::from(kept.vui.is_none());
                let vui = kept.vui.get_or_insert_default();
                let typed = described.colour.is_some() || described.full_range;
                vui.signal = typed.then_some(SignalType {
                    video_format: 5,
                    video_full_range: described.full_range,
                    colour_description: described.colour.map(|[p, t, m]| (p, t, m)),
                });
                vui.chroma_sample_loc = described.siting.map(|s| (s, s));
                assert_eq!(read, kept, "{name} {described:?}");
                // Said again, it stays as it is.
                assert_eq!(saying.sequence(VideoCodec::H265, &new).unwrap(), new);
            }
        }
    }
    assert!(without >= 25);
}

/// `like`'s set as an encoder without usability information might write it: made of the least a set
/// may hold, at `like`'s size.
fn bare_h265(like: &hevc::Sps) -> Vec<u8> {
    let mut bits = String::from("0000" /* the video parameter set's ID */);
    bits += "0001"; // one sub-layer, its nesting said
    bits += "00000001"; // Main
    bits += &"0".repeat(32 + 48);
    bits += "00111100"; // level 2
    let ue = |v: u32| {
        let code = format!("{:b}", v + 1);
        "0".repeat(code.len() - 1) + &code
    };
    bits += &ue(0);
    bits += &ue(1);
    bits += &ue(like.pic_width_in_luma_samples);
    bits += &ue(like.pic_height_in_luma_samples);
    bits += "0";
    bits += &[0, 0, 4].map(ue).concat(); // depths and order count bits
    bits += "1";
    bits += &[1, 0, 0].map(ue).concat(); // the one sub-layer's pictures
    bits += &[0, 3, 0, 3, 0, 0].map(ue).concat(); // block sizes
    bits += "0000"; // no scaling lists, asymmetric partitions, offsets or PCM
    bits += &ue(0);
    bits += "000"; // no long-term pictures, motion vector prediction in time or smoothing
    bits += "00"; // no usability information and no extension
    packed(&[0x42, 1], &bits)
}

/// A NAL unit of `header` and the payload `bits`, ended as every payload is.
fn packed(header: &[u8], bits: &str) -> Vec<u8> {
    let mut bits = format!("{bits}1");
    bits += &"0".repeat(bits.len().next_multiple_of(8) - bits.len());
    let mut out = header.to_vec();
    for byte in bits.as_bytes().chunks(8) {
        let byte = u8::from_str_radix(std::str::from_utf8(byte).unwrap(), 2).unwrap();
        if byte <= 3 && out.ends_with(&[0, 0]) {
            out.push(3);
        }
        out.push(byte);
    }
    out
}

#[test]
fn an_h264_set_says_it_and_all_else_as_before() {
    let limits = Limits::default();
    let mut old: Vec<Vec<u8>> = ["high-176x144.h264", "pyramid-176x144.h264"]
        .iter()
        .chain(&["mbaff-176x144.h264"])
        .flat_map(|name| sequences(&stream("pieria-gpu", name), |b| b & 0x1F == 7))
        .collect();
    // Constrained Baseline of 176x144 at level 1.1, without usability information.
    let bare = "01000010 11000000 00001011 1 1 1 010 010 0 0001011 0001001 1 1 0 0";
    old.push(packed(&[0x67], &bare.replace(' ', "")));
    let mut without = 0;
    for (old, described) in old.iter().flat_map(|o| signals().map(|d| (o, d))) {
        let saying = Saying::of(VideoCodec::H264, &described).unwrap();
        let new = saying.sequence(VideoCodec::H264, old).unwrap();
        let mut kept = h264::parse_sequence(old, &limits).unwrap();
        without += u32::from(kept.vui.is_none());
        let vui = kept.vui.get_or_insert_default();
        let typed = described.colour.is_some() || described.full_range;
        let [primaries, transfer, matrix] = described.colour.unwrap_or([2; 3]);
        vui.colour = typed.then_some(pieria_headers::Colour {
            primaries,
            transfer,
            matrix,
            full_range: described.full_range,
        });
        vui.chroma_sample_loc = described.siting.map(|s| (s.into(), s.into()));
        assert_eq!(h264::parse_sequence(&new, &limits).unwrap(), kept);
    }
    assert_eq!(without, 5);
}

#[test]
fn every_key_picture_has_the_light_and_nothing_else_changes() {
    let codec = VideoCodec::H265;
    let stream = stream("pieria-nvenc", "hevc-main10-64x48.h265");
    let (mut old_sets, mut sets) = <(ParameterSets, ParameterSets)>::default();
    let old = samples(codec, &stream, &mut old_sets).unwrap();
    let saying = Saying::of(codec, &hdr10());
    let new = samples_saying(codec, &stream, &mut sets, saying.as_ref()).unwrap();
    assert_ne!(old_sets.sps, sets.sps);
    assert_eq!(
        (old_sets.vps, old_sets.pps),
        (sets.vps.clone(), sets.pps.clone())
    );
    assert_eq!(old.len(), new.len());
    let mut keys = 0;
    for (old, new) in old.iter().zip(&new) {
        let (light, others): (Vec<&[u8]>, Vec<_>) = (units(new).into_iter())
            .partition(|u| u[0] >> 1 == 39 && sei_light(&u[2..]) != Default::default());
        assert_eq!(others, units(old));
        if !new.keyframe {
            assert!(light.is_empty());
            continue;
        }
        keys += 1;
        // They come before the picture's slices.
        assert!(units(new).last().unwrap()[0] >> 1 < 32);
        let [display, content] = light[..] else {
            panic!("{} messages", light.len());
        };
        let display = sei_light(&display[2..]).mastering.unwrap();
        let expected = Mastering {
            primaries: [[13_250, 34_500], [7_500, 3_000], [34_000, 16_000]],
            white: [15_635, 16_450],
            max_luminance: 10_000_000,
            min_luminance: 1,
        };
        assert_eq!(display, expected);
        let content = sei_light(&content[2..]).content;
        let (max_cll, max_fall) = (1_000, 400);
        assert_eq!(content, Some(ContentLight { max_cll, max_fall }));
    }
    assert!(keys > 0);
}

#[test]
fn nothing_said_and_sets_that_dont_read_leave_the_output_as_it_is() {
    let nothing = Described::default();
    for codec in [VideoCodec::H264, VideoCodec::H265] {
        assert_eq!(Saying::of(codec, &nothing), None);
        let saying = Saying::of(codec, &hdr10()).unwrap();
        assert_eq!(saying.sequence(codec, &[0x67, 1, 2]), None);
        assert_eq!(saying.sequence(codec, &[]), None);
    }
    assert_eq!(Saying::of(VideoCodec::Av1, &hdr10()), None);
    // H.264's at 8 bits have no light.
    let h264 = Saying::of(VideoCodec::H264, &hdr10()).unwrap();
    assert!(h264.messages().is_empty());
}
