#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

/// A stream as a file with one Motion JPEG stream gives it: three frames at 25 a second.
fn header_stream() -> AviStream {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-avi/tests/files/mjpeg-pcm.avi");
    let data = std::fs::read(file).unwrap();
    pieria_avi::read(data.as_slice(), &Limits::default())
        .unwrap()
        .streams
        .remove(0)
}

fn audio_stream(tag: u16) -> AviStream {
    let mut s = header_stream();
    s.format = Format::Audio(WaveFormat {
        format_tag: tag,
        channels: 2,
        samples_per_sec: 48_000,
        avg_bytes_per_sec: 0,
        block_align: 4,
        bits_per_sample: 16,
        extensible: None,
        extra: Vec::new(),
    });
    s
}

#[test]
fn names_audio_by_its_tag_and_others_by_the_tags_number() {
    assert_eq!(codec(&audio_stream(0x2001)), Codec::Dts);
    assert_eq!(codec(&audio_stream(0x1610)), Codec::Aac);
    assert_eq!(
        codec(&audio_stream(0x0161)),
        Codec::Other("0x0161".to_owned())
    );
}

#[test]
fn a_streams_length_is_its_headers_unless_the_file_is_cut_short() {
    let s = header_stream();
    let entry = pieria_avi::Entry {
        offset: 0,
        size: 10,
        keyframe: Some(true),
    };
    let entries = [entry; 2];
    assert_eq!(s.length, 3);
    assert_eq!(duration_ns(&s, &entries, false), Some(120_000_000));
    assert_eq!(duration_ns(&s, &entries, true), Some(80_000_000));
    let mut unknown = s.clone();
    unknown.length = 0;
    assert_eq!(duration_ns(&unknown, &entries, false), Some(80_000_000));
}
