use std::path::PathBuf;

use super::*;

fn file(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

/// Each sample's units, by their headers' first byte.
fn headers(sample: &Sample) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 4 <= sample.data.len() {
        let len = u32::from_be_bytes(sample.data[at..at + 4].try_into().unwrap()) as usize;
        out.push(sample.data[at + 4]);
        at += 4 + len;
    }
    assert_eq!(at, sample.data.len());
    out
}

#[test]
fn splits_an_h264_stream_into_its_pictures_without_the_parameter_sets() {
    let stream = file("h264-pyramid-176x144.h264");
    let mut sets = ParameterSets::default();
    let samples = samples(VideoCodec::H264, &stream, &mut sets).unwrap();
    // As many as ffmpeg's decoder puts out (one CRC a picture).
    let pictures = String::from_utf8(file("h264-pyramid-176x144.crc")).unwrap();
    assert_eq!(samples.len(), pictures.lines().count());
    for sample in &samples {
        let kinds: Vec<u8> = headers(sample).iter().map(|h| h & 0x1F).collect();
        assert!(!kinds.contains(&7) && !kinds.contains(&8), "{kinds:?}");
        assert!(kinds.iter().any(|k| matches!(k, 1 | 5)));
    }
    // An IDR picture every 12.
    let idr: Vec<usize> = (0..samples.len())
        .filter(|&i| samples[i].keyframe)
        .collect();
    assert_eq!(idr, [0, 12]);
    assert!(sets.sps.is_some() && sets.pps.is_some() && sets.vps.is_none());
    let record = sets.record(VideoCodec::H264).unwrap();
    let parsed = config::parse_avc_config(&record).unwrap();
    assert_eq!(parsed.sps, [sets.sps.clone().unwrap()]);
    assert_eq!(parsed.nal_length_size, 4);
}

#[test]
fn splits_an_h265_stream_and_its_record_reads() {
    let stream = file("hevc-open-gop-176x144.h265");
    let mut sets = ParameterSets::default();
    let samples = samples(VideoCodec::H265, &stream, &mut sets).unwrap();
    let pictures = String::from_utf8(file("hevc-open-gop-176x144.crc")).unwrap();
    // The CRA pictures' leading pictures are coded too: the stream holds every picture.
    assert!(samples.len() >= pictures.lines().count());
    for sample in &samples {
        let kinds: Vec<u8> = headers(sample).iter().map(|h| (h >> 1) & 0x3F).collect();
        assert!(kinds.iter().all(|k| !(32..=34).contains(k)), "{kinds:?}");
    }
    // The first picture is the stream's one IDR picture; its CRA pictures aren't.
    let idr: Vec<usize> = (0..samples.len())
        .filter(|&i| samples[i].keyframe)
        .collect();
    assert_eq!(idr, [0]);
    let record = sets.record(VideoCodec::H265).unwrap();
    assert!(config::parse_hevc_config(&record).is_ok());
}

/// An H.264 slice of `kind` (1 or 5) that is or isn't its picture's first.
fn slice(kind: u8, first: bool, tail: u8) -> Vec<u8> {
    vec![
        0,
        0,
        0,
        1,
        0x60 | kind,
        if first { 0x88 } else { 0x08 },
        tail,
    ]
}

#[test]
fn keeps_a_pictures_slices_and_units_before_them_together() {
    let mut stream = vec![0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3];
    stream.extend([0, 0, 1, 0x06, 9]); // SEI before the first slice
    stream.extend(slice(5, true, 1));
    stream.extend(slice(5, false, 2));
    stream.extend(slice(1, true, 3));
    stream.extend([0, 0, 1, 0x0A]); // end of sequence, after the last slice
    let mut sets = ParameterSets::default();
    let got = samples(VideoCodec::H264, &stream, &mut sets).unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(headers(&got[0]), [0x06, 0x65, 0x65]);
    assert!(got[0].keyframe);
    assert_eq!(headers(&got[1]), [0x61, 0x0A]);
    assert!(!got[1].keyframe);
    assert_eq!(sets.sps.as_deref(), Some(&[0x67, 1, 2][..]));
    assert_eq!(sets.pps.as_deref(), Some(&[0x68, 3][..]));
}

#[test]
fn refuses_parameter_sets_that_change_and_slices_that_start_nothing() {
    let mut sets = ParameterSets::default();
    let mut first = vec![0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3];
    first.extend(slice(5, true, 1));
    samples(VideoCodec::H264, &first, &mut sets).unwrap();
    // The same sets again are fine; others aren't.
    assert!(samples(VideoCodec::H264, &first, &mut sets).is_ok());
    let mut changed = vec![0, 0, 0, 1, 0x67, 1, 9, 0, 0, 1, 0x68, 3];
    changed.extend(slice(5, true, 1));
    assert!(samples(VideoCodec::H264, &changed, &mut sets).is_err());
    let orphan = slice(1, false, 1);
    assert!(samples(VideoCodec::H264, &orphan, &mut ParameterSets::default()).is_err());
}

#[test]
fn a_record_needs_its_parameter_sets() {
    let sets = ParameterSets::default();
    assert!(sets.record(VideoCodec::H264).is_err());
    let no_vps = ParameterSets {
        vps: None,
        sps: Some(vec![0x42, 1]),
        pps: Some(vec![0x44, 1]),
        more_pps: Vec::new(),
    };
    assert!(no_vps.record(VideoCodec::H265).is_err());
}

#[test]
fn an_h265_stream_may_open_with_several_picture_parameter_sets() {
    let stream = file("hevc-open-gop-176x144.h265");
    let units: Vec<&[u8]> = pieria_headers::nal::annex_b(&stream);
    let of = |kind: u8| *units.iter().find(|u| u[0] >> 1 == kind).unwrap();
    // The same set under ID 1: `ue(v)` 0 is "1" and 1 is "010", so the bits after move by two.
    let pps = of(34);
    let mut second = pps[..2].to_vec();
    let bits: Vec<u8> = pps[2..]
        .iter()
        .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1))
        .collect();
    let moved: Vec<u8> = [0, 1, 0].iter().chain(&bits[1..]).copied().collect();
    second.extend(
        moved
            .chunks(8)
            .map(|c| (0..8).fold(0, |v, i| v << 1 | c.get(i).copied().unwrap_or(0))),
    );
    // Zeros past the stop bit belong to no unit.
    while second.last() == Some(&0) {
        second.pop();
    }
    let slice = *units.iter().find(|u| matches!(u[0] >> 1, 19 | 20)).unwrap();
    let join = |units: &[&[u8]]| -> Vec<u8> {
        units
            .iter()
            .flat_map(|u| [&[0, 0, 0, 1][..], u].concat())
            .collect()
    };
    let mut sets = ParameterSets::default();
    let opening = join(&[of(32), of(33), pps, &second, slice]);
    samples(VideoCodec::H265, &opening, &mut sets).unwrap();
    assert!(samples(VideoCodec::H265, &opening, &mut sets).is_ok());
    let record = sets.record(VideoCodec::H265).unwrap();
    let parsed = config::parse_hevc_config(&record).unwrap();
    let pictures = parsed.arrays.iter().find(|a| a.nal_type == 34).unwrap();
    assert_eq!(pictures.units, [pps.to_vec(), second.clone()]);
    // A set the stream didn't open with is refused.
    let third = [pps, &[0x55]].concat();
    let later = join(&[of(32), of(33), pps, &third, slice]);
    assert!(samples(VideoCodec::H265, &later, &mut sets).is_err());
}

/// AV1 as the Vulkan encoder writes it: temporal units, each with its temporal delimiter, the
/// sequence header before each key frame (`pieria-gpu`'s test stream, two segments of a key
/// frame and an inter frame).
fn av1_stream() -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-gpu/tests/files/av1-ipp-8-64x64.obu");
    std::fs::read(path).unwrap()
}

#[test]
fn splits_av1_into_temporal_units_without_their_delimiters() {
    let stream = av1_stream();
    let mut sets = ParameterSets::default();
    let samples = samples(VideoCodec::Av1, &stream, &mut sets).unwrap();
    let keys: Vec<bool> = samples.iter().map(|s| s.keyframe).collect();
    assert_eq!(keys, [true, false, true, false]);
    let header = sets.sps.clone().unwrap();
    assert_eq!(header[0] >> 3 & 0x0F, 1, "a sequence header OBU");
    for sample in &samples {
        assert_ne!(sample.data[0] >> 3 & 0x0F, 2, "no temporal delimiter");
        assert_eq!(sample.data.starts_with(&header), sample.keyframe);
    }
    let total: usize = samples.iter().map(|s| s.data.len()).sum();
    assert_eq!(
        total + 4 * 2,
        stream.len(),
        "every OBU kept but the delimiters"
    );
    let record = sets.record(VideoCodec::Av1).unwrap();
    let parsed = pieria_headers::av1::parse_av1_config(&record).unwrap();
    assert_eq!(parsed.config_obus, header);
    assert!(sets.record(VideoCodec::H264).is_err(), "no SPS or PPS");
}

#[test]
fn refuses_av1_segments_with_another_sequence_header() {
    let stream = av1_stream();
    let mut sets = ParameterSets::default();
    samples(VideoCodec::Av1, &stream, &mut sets).unwrap();
    let mut other = sets.sps.clone().unwrap();
    let last = other.len() - 1;
    other[last] ^= 0x01;
    sets.sps = Some(other);
    assert!(samples(VideoCodec::Av1, &stream, &mut sets).is_err());
    assert!(ParameterSets::default().record(VideoCodec::Av1).is_err());
}
