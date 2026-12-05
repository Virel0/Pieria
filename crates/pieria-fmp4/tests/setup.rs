//! Builds each configuration box from what Matroska or the frames carry, and checks it against
//! the box ffmpeg wrote for the same stream in the HLS output `tests/files/make.sh` made.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_fmp4::setup::{alac, dac3, dec3, dfla, dops, esds, object_type};
use pieria_mp4::{Movie, fragments};

fn read(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

/// The HLS output `name`, read: the movie, and the file.
fn hls(name: &str) -> (Movie, Vec<u8>) {
    let file = read(name);
    (
        pieria_mp4::read(&file[..], &Limits::default()).unwrap(),
        file,
    )
}

/// The body of the audio track's configuration box `kind` in the HLS output `name`.
fn ffmpegs(name: &str, kind: &[u8; 4]) -> Vec<u8> {
    let (movie, _) = hls(name);
    let audio = movie.tracks.iter().find(|t| t.id == 2).unwrap();
    audio.entries[0].atom(kind).unwrap().to_vec()
}

/// The audio track's first frame in the HLS output `name`.
fn first_audio_frame(name: &str) -> Vec<u8> {
    let (movie, file) = hls(name);
    let limits = Limits::default();
    let first = fragments(&file[..], &movie, &limits)
        .map(Result::unwrap)
        .find(|s| s.track == 2)
        .unwrap();
    let at = usize::try_from(first.sample.offset).unwrap();
    file[at..at + first.sample.size as usize].to_vec()
}

/// The codec private data of the Matroska file `name`'s only track.
fn codec_private(name: &str) -> Vec<u8> {
    let file = read(name);
    let mkv = pieria_mkv::read(&file[..], &Limits::default()).unwrap();
    mkv.tracks[0].codec_private.clone()
}

#[test]
fn dac3_and_dec3_from_the_first_frame_are_ffmpegs() {
    let built = dac3(&first_audio_frame("hevc-ac3.mp4")).unwrap();
    assert_eq!(built, ffmpegs("hevc-ac3.mp4", b"dac3"));
    let built = dec3(&first_audio_frame("hevc-eac3.mp4")).unwrap();
    assert_eq!(built, ffmpegs("hevc-eac3.mp4", b"dec3"));
}

/// A builder, from Matroska's codec private data to a box's body.
type Build = fn(&[u8]) -> Vec<u8>;

#[test]
fn boxes_from_matroska_codec_private_data_are_ffmpegs() {
    let cases: [(&str, &str, &[u8; 4], Build); 4] = [
        ("audio-opus.mkv", "hevc-opus.mp4", b"dOps", |d| {
            dops(d).unwrap()
        }),
        ("audio-flac.mkv", "hevc-flac.mp4", b"dfLa", |d| {
            dfla(d).unwrap()
        }),
        ("audio-alac.mkv", "hevc-alac.mp4", b"alac", |d| {
            alac(d).unwrap()
        }),
        ("audio-aac.mkv", "hevc-aac.mp4", b"esds", |d| {
            esds(2, object_type::AAC, 0, 0, Some(d)).unwrap()
        }),
    ];
    for (mkv, mp4, kind, build) in cases {
        assert_eq!(build(&codec_private(mkv)), ffmpegs(mp4, kind), "{mkv}");
    }
}

#[test]
fn mp3s_esds_is_ffmpegs() {
    let theirs = ffmpegs("hevc-mp3.mp4", b"esds");
    let read = pieria_headers::esds::parse_esds(&theirs).unwrap();
    let built = esds(
        read.es_id,
        object_type::MP3,
        read.max_bit_rate,
        read.avg_bit_rate,
        None,
    )
    .unwrap();
    assert_eq!(built, theirs);
    assert_eq!((read.es_id, read.object_type), (2, 0x6B));
}
