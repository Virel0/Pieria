use super::*;

/// The start of an MPEG-1 layer II frame header at 48 kHz and 64 kbit/s, 192 bytes long.
const LAYER_II: [u8; 4] = [0xFF, 0xFD, 0x44, 0xC4];

fn frames(before: &[u8], count: usize) -> Vec<u8> {
    let mut out = before.to_vec();
    for _ in 0..count {
        out.extend_from_slice(&LAYER_II);
        out.extend_from_slice(&[0; 188]);
    }
    out
}

#[test]
fn names_mpeg_audio_by_a_frame_another_follows() {
    let length = pieria_mp3::Header::parse(&LAYER_II).unwrap().frame_length();
    assert_eq!(length, 192);
    assert_eq!(mpeg_or_aac(&frames(&[], 2)), Some(Codec::Mp2));
    // A stream cut within a frame, with bytes in it that look like a header.
    let cut = frames(&[1, 0xFF, 0xFD, 0x44, 0xC4, 9, 9], 3);
    assert_eq!(mpeg_audio_start(&cut), Some(7));
    assert_eq!(mpeg_or_aac(&cut), Some(Codec::Mp2));
    assert_eq!(mpeg_or_aac(&[0; 400]), None);
}

#[test]
fn tells_mpeg_1_and_mpeg_2_video_by_the_sequence_extension() {
    let header = [
        0, 0, 1, 0xB3, 0x04, 0x00, 0x30, 0x23, 0xFF, 0xFF, 0xE0, 0x18,
    ];
    let extension = [0, 0, 1, 0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00];
    let picture = [0, 0, 1, 0, 0, 0x0F, 0xFF, 0xF8];
    let codec = |data: &[u8]| sequence(data).map(|(codec, _)| codec);
    let mpeg2 = [&header[..], &extension, &picture].concat();
    assert_eq!(codec(&mpeg2), Some(Codec::Mpeg2Video));
    assert_eq!(
        codec(&[&header[..], &picture].concat()),
        Some(Codec::Mpeg1Video)
    );
    assert_eq!(codec(&picture), None);
}

#[test]
fn a_header_the_data_ends_after_tells_neither() {
    let header = [
        0, 0, 1, 0xB3, 0x04, 0x00, 0x30, 0x23, 0xFF, 0xFF, 0xE0, 0x18,
    ];
    let extension = [0, 0, 1, 0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00];
    let whole = [&header[..], &extension].concat();
    for end in header.len()..whole.len() {
        assert_eq!(sequence(&whole[..end]).map(|s| s.0), None, "{end}");
    }
    assert_eq!(sequence(&whole).map(|s| s.0), Some(Codec::Mpeg2Video));
}
