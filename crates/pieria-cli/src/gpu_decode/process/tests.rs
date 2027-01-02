use std::path::PathBuf;

use super::*;

fn probe_file(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-probe/tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

fn container() -> pieria_probe::Colour {
    pieria_probe::Colour {
        primaries: 1,
        transfer: 1,
        matrix: 6,
        full_range: Some(false),
    }
}

/// Annex L's sequence layer for pictures of `width` by `height`.
fn layer(width: u32, height: u32) -> Vec<u8> {
    let mut out = 0xC5FF_FFFF_u32.to_le_bytes().to_vec();
    out.extend(4_u32.to_le_bytes());
    out.extend([0x4E, 0x29, 0x1A, 0x01]);
    for word in [height, width, 12, 0, 0, u32::MAX] {
        out.extend(word.to_le_bytes());
    }
    out
}

#[test]
fn vc1_takes_its_colour_from_the_containers_description() {
    let described = container();
    let stream = Stream::starting(Codec::Vc1, Some(&described));
    assert_eq!(
        stream.colour,
        Some(Described {
            primaries: 1,
            transfer: 1,
            matrix: 6,
            full_range: false,
        })
    );
    assert!(!stream.sequence, "no sequence header yet");
    assert_eq!(Stream::starting(Codec::Vc1, None).colour, None);
    // The other codecs read theirs from their own units.
    for codec in [Codec::H264, Codec::H265, Codec::Av1, Codec::Vp9] {
        assert_eq!(Stream::starting(codec, Some(&described)), Stream::default());
    }
}

#[test]
fn an_advanced_profile_sequence_header_starts_vc1s_processing() {
    let data = probe_file("vc1-advanced.vc1");
    let units = nal::annex_b(&data);
    let described = container();
    let mut stream = Stream::starting(Codec::Vc1, Some(&described));
    let wanted = Wanted {
        scale: Some([88, 72]),
        ..Wanted::default()
    };
    assert_eq!(stream.process(&wanted).unwrap(), None);
    // Units that aren't a sequence header say nothing.
    let limits = Limits::default();
    for unit in units.iter().filter(|u| u[0] != vc1::SEQUENCE_HEADER) {
        stream.see(Codec::Vc1, unit, &limits);
    }
    assert!(!stream.sequence);
    let header = units.iter().find(|u| u[0] == vc1::SEQUENCE_HEADER).unwrap();
    stream.see(Codec::Vc1, header, &limits);
    assert!(stream.sequence && !stream.vc1_layer);
    assert_eq!((stream.height, stream.siting), (144, 0));
    let p = stream.process(&wanted).unwrap().unwrap();
    assert_eq!(p.size, Some([88, 72]));
    assert!(!p.input_full_range && !p.output_full_range);
    assert_eq!(p.input_siting, Siting::Left);
    // The matrix is the description's: BT.601 here.
    let to709 = Wanted {
        matrix: Some(Matrix::Bt709),
        ..Wanted::default()
    };
    let p = stream.process(&to709).unwrap().unwrap();
    let from = Matrix::Bt601;
    assert_eq!(
        p.colour,
        Colour::Matrix {
            from,
            to: Matrix::Bt709
        }
    );
}

#[test]
fn a_sequence_layer_starts_vc1s_processing_once() {
    let limits = Limits::default();
    let mut stream = Stream::starting(Codec::Vc1, None);
    stream.see(Codec::Vc1, &layer(1280, 720), &limits);
    assert!(stream.sequence && stream.vc1_layer);
    assert_eq!(stream.height, 720);
    // Frames follow without start codes: one that looks like a sequence layer or a sequence
    // header changes nothing.
    stream.see(Codec::Vc1, &layer(320, 240), &limits);
    let data = probe_file("vc1-advanced.vc1");
    let units = nal::annex_b(&data);
    let header = units.iter().find(|u| u[0] == vc1::SEQUENCE_HEADER).unwrap();
    stream.see(Codec::Vc1, header, &limits);
    assert_eq!(stream.height, 720);
}

#[test]
fn tells_a_sequence_layer_by_its_shape() {
    assert_eq!(vc1_layer_height(&layer(352, 288)), Some(288));
    let mut short = layer(352, 288);
    short.pop();
    assert_eq!(vc1_layer_height(&short), None);
    let mut other = layer(352, 288);
    other[3] = 0x85;
    assert_eq!(vc1_layer_height(&other), None);
    let mut sized = layer(352, 288);
    sized[4] = 5;
    assert_eq!(vc1_layer_height(&sized), None);
    assert_eq!(vc1_layer_height(&[]), None);
}

/// A sequence that differs from the one before has none of that one's HDR light, which stays with
/// the parameter sets repeated within its own.
#[test]
fn hdr_light_ends_with_its_sequence() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/joined/hevc-colour-change-96x64.h265");
    let data = std::fs::read(path).unwrap();
    let units = nal::annex_b(&data);
    let limits = Limits::default();
    let mut stream = Stream::default();
    let mut lights = Vec::new();
    let sets: Vec<usize> = (0..units.len())
        .filter(|&i| (units[i][0] >> 1) & 0x3F == 33)
        .collect();
    assert_eq!(sets.len(), 2);
    for unit in &units[..sets[1]] {
        stream.see(Codec::H265, unit, &limits);
    }
    lights.push(stream.light);
    stream.see(Codec::H265, units[sets[0]], &limits);
    lights.push(stream.light);
    stream.see(Codec::H265, units[sets[1]], &limits);
    let own = Light {
        mastering_peak: Some(4000.0),
        mastering_black: Some(0.005),
        max_cll: Some(3000.0),
    };
    assert_eq!(lights, [own, own]);
    assert_eq!(stream.light, Light::default());
}

#[test]
fn progressive_vc1_has_nothing_to_be_made_whole() {
    let data = probe_file("vc1-advanced.mkv");
    let report = pieria_probe::probe(&data[..], &Limits::default()).unwrap();
    let details = report.streams.into_iter().map(|s| s.details);
    let details = details.filter_map(|d| match d {
        pieria_probe::Details::Video(video) => Some(video),
        _ => None,
    });
    let [mut video] = details.collect::<Vec<_>>().try_into().unwrap();
    assert_eq!(video.interlaced, Some(false));
    let wanted = Wanted {
        deinterlace: true,
        ..Wanted::default()
    };
    let asks = |codec, video: &pieria_probe::Video| wanted.of(codec, video).deinterlace;
    assert!(!asks(Codec::Vc1, &video));
    // Of H.264 that is said of the first picture alone.
    assert!(asks(Codec::H264, &video));
    assert!(!asks(Codec::H265, &video));
    // But no picture is interlaced where none can be.
    let frames = pieria_probe::Video {
        frames_only: true,
        ..video.clone()
    };
    assert!(!asks(Codec::H264, &frames));
    for interlaced in [None, Some(true)] {
        video.interlaced = interlaced;
        assert!(asks(Codec::Vc1, &video));
    }
}
