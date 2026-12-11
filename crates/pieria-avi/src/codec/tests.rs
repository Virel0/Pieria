#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::testing::{file, pcm, video};
use pieria_core::Limits;

fn streams() -> Vec<Stream> {
    let data = file(
        &[
            video(b"avc1", 1, &[]),
            video(b"xvid", 1, &[]),
            video(b"MJPG", 1, &[]),
            video(b"WMV3", 1, &[]),
            pcm(1),
        ],
        &[],
        &[],
    );
    crate::read(data.as_slice(), &Limits::default())
        .unwrap()
        .streams
}

#[test]
fn names_codecs_by_their_codes_whatever_their_case() {
    assert_eq!(video_codec(*b"x264"), VideoCodec::H264);
    assert_eq!(video_codec(*b"DX50"), VideoCodec::Mpeg4Part2);
    assert_eq!(video_codec(*b"hev1"), VideoCodec::Hevc);
    assert_eq!(video_codec(*b"mjpg"), VideoCodec::Mjpeg);
    assert_eq!(video_codec([0; 4]), VideoCodec::Uncompressed);
    assert_eq!(video_codec(*b"DIV3"), VideoCodec::Other);
}

#[test]
fn tells_keyframes_by_each_codecs_data() {
    let s = streams();
    let idr = [0, 0, 0, 1, 0x65, 0x88];
    let non_idr = [0, 0, 0, 1, 0x41, 0x9A];
    assert!(is_keyframe(&s[0], &idr) && !is_keyframe(&s[0], &non_idr));
    let vol_then_intra = [0, 0, 1, 0xB0, 1, 0, 0, 1, 0xB6, 0x10];
    assert!(is_keyframe(&s[1], &vol_then_intra));
    assert!(!is_keyframe(&s[1], &[0, 0, 1, 0xB6, 0x50]));
    assert!(is_keyframe(&s[2], b"\xFF\xD8"));
    assert!(!is_keyframe(&s[3], b"anything"));
    assert!(is_keyframe(&s[4], b"pcm"));
}

#[test]
fn counts_the_frames_a_packed_chunk_holds() {
    let packed = [0, 0, 1, 0xB6, 0x50, 9, 9, 0, 0, 1, 0xB6, 0x90, 9];
    assert_eq!(frames_in_chunk(&packed), 2);
    assert_eq!(frames_in_chunk(&[0, 0, 1, 0xB6, 0x50]), 1);
    assert_eq!(frames_in_chunk(&[0x7F]), 0);
}
