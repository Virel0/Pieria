#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::Extensible;
use crate::testing::{avih, chunk, list, pcm, strh, video, wave, words};

fn parse_all(items: &[Vec<u8>]) -> Result<Headers, Error> {
    parse(&items.concat(), 0, &Limits::default())
}

#[test]
fn reads_streams_with_names_properties_and_total_frames() {
    let vprp = chunk(b"vprp", &words(&[0, 0, 25, 64, 48, 0x0010_0009, 64, 48, 1]));
    let h = parse_all(&[
        avih(2),
        video(b"H264", 25, &[chunk(b"strn", b"Pictures\0"), vprp]),
        pcm(8000),
        list(b"LIST", b"odml", &[chunk(b"dmlh", &words(&[1234]))]),
    ])
    .unwrap();
    assert_eq!(h.main.micro_sec_per_frame, 40_000);
    assert_eq!(h.main.flags, 0x10);
    assert_eq!(h.total_frames, Some(1234));
    let v = &h.streams[0];
    assert_eq!(
        (v.kind, v.scale, v.rate, v.length),
        (StreamKind::Video, 1, 25, 25)
    );
    assert_eq!(v.name.as_deref(), Some("Pictures"));
    let p = v.properties.unwrap();
    assert_eq!(p.frame_aspect_ratio, (16, 9));
    assert_eq!(
        (p.frame_width, p.frame_height, p.fields_per_frame),
        (64, 48, 1)
    );
    let Format::Video(b) = &v.format else {
        panic!()
    };
    assert_eq!((b.width, b.height, &b.compression), (64, 48, b"H264"));
    let a = &h.streams[1];
    assert_eq!((a.kind, a.sample_size), (StreamKind::Audio, 2));
    let Format::Audio(w) = &a.format else {
        panic!()
    };
    assert_eq!((w.format_tag, w.channels, w.samples_per_sec), (1, 1, 8000));
}

#[test]
fn takes_the_tag_an_extensible_formats_sub_format_stands_for() {
    let mut extra = Vec::new();
    extra.extend_from_slice(&24u16.to_le_bytes());
    extra.extend_from_slice(&0x3Fu32.to_le_bytes());
    extra.extend_from_slice(&1u16.to_le_bytes());
    extra.extend_from_slice(&[0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
    let stream = list(
        b"LIST",
        b"strl",
        &[
            strh(b"auds", 1, 48_000, 0, 18),
            wave(0xFFFE, 6, 48_000, 18, 24, &extra),
        ],
    );
    let h = parse_all(&[avih(1), stream]).unwrap();
    let Format::Audio(w) = &h.streams[0].format else {
        panic!()
    };
    assert_eq!(w.format_tag, 1);
    assert_eq!(
        w.extensible,
        Some(Extensible {
            valid_bits: 24,
            channel_mask: 0x3F
        })
    );
    assert!(w.extra.is_empty());
}

#[test]
fn keeps_a_codecs_setup_data_after_its_format() {
    let stream = list(
        b"LIST",
        b"strl",
        &[
            strh(b"auds", 1024, 48_000, 0, 0),
            wave(0xFF, 2, 48_000, 1, 0, &[0x11, 0x90]),
        ],
    );
    let h = parse_all(&[avih(1), stream]).unwrap();
    let Format::Audio(w) = &h.streams[0].format else {
        panic!()
    };
    assert_eq!(
        (w.format_tag, w.extra.as_slice()),
        (0xFF, &[0x11, 0x90][..])
    );
}

#[test]
fn reads_the_short_waveformat_without_bits_or_extra_size() {
    let w = wave_format(
        &[0x55, 0, 1, 0, 0x44, 0xAC, 0, 0, 0x40, 0x1F, 0, 0, 1, 0],
        0,
    )
    .unwrap();
    assert_eq!(
        (w.format_tag, w.bits_per_sample, w.extra.len()),
        (0x55, 0, 0)
    );
}

#[test]
fn refuses_a_header_list_without_its_main_header_or_a_stream_without_its_header() {
    assert!(matches!(parse_all(&[pcm(1)]), Err(Error::Invalid { .. })));
    let headless = list(b"LIST", b"strl", &[wave(1, 1, 8000, 2, 16, &[])]);
    assert!(matches!(
        parse_all(&[avih(1), headless]),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn refuses_more_streams_than_chunk_codes_can_number() {
    let mut items = vec![avih(101)];
    items.extend(std::iter::repeat_n(pcm(1), 101));
    assert!(matches!(parse_all(&items), Err(Error::Unsupported { .. })));
}

#[test]
fn a_chunk_running_past_the_list_is_an_error() {
    let mut items = avih(1);
    items.extend_from_slice(b"strl\xFF\0\0\0");
    assert!(matches!(
        parse(&items, 0, &Limits::default()),
        Err(Error::Truncated { .. })
    ));
}
