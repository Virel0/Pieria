//! Reads the files `tests/files/make.sh` made with ffmpeg, and checks what Pieria finds against
//! what ffprobe reports for the same files.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_mkv::{DocType, Interlacing, Matroska, TrackKind, read};

fn open(name: &str) -> Matroska {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    read(&file, &Limits::default()).unwrap()
}

#[test]
fn h264_aac_and_subrip_with_languages_names_and_flags() {
    let mkv = open("h264-aac-srt.mkv");
    assert_eq!(mkv.doc_type, DocType::Matroska);
    // ffprobe: duration=1.021000
    assert_eq!(mkv.info.duration_ns, Some(1_021_000_000));
    assert_eq!(mkv.tracks.len(), 3);

    let video = &mkv.tracks[0];
    assert_eq!(
        (video.kind, video.codec_id.as_str()),
        (TrackKind::Video, "V_MPEG4/ISO/AVC")
    );
    // ffprobe: width=64, height=48, extradata_size=37
    let picture = video.video.as_ref().unwrap();
    assert_eq!((picture.pixel_width, picture.pixel_height), (64, 48));
    assert_eq!(video.codec_private.len(), 37);

    let audio = &mkv.tracks[1];
    assert_eq!(
        (audio.kind, audio.codec_id.as_str()),
        (TrackKind::Audio, "A_AAC")
    );
    // ffprobe: sample_rate=48000, channels=2, extradata_size=5, language=fra, title=Stereo
    let samples = audio.audio.as_ref().unwrap();
    assert_eq!(
        (samples.sampling_frequency, samples.channels),
        (48_000.0, 2)
    );
    assert_eq!(audio.codec_private.len(), 5);
    assert_eq!(audio.language, "fra");
    assert_eq!(audio.name.as_deref(), Some("Stereo"));

    let subs = &mkv.tracks[2];
    assert_eq!(
        (subs.kind, subs.codec_id.as_str()),
        (TrackKind::Subtitle, "S_TEXT/UTF8")
    );
    // ffprobe: language=jpn, disposition forced=1, default=0 on every stream
    assert_eq!(subs.language, "jpn");
    assert!(subs.forced);
    assert!(mkv.tracks.iter().all(|t| !t.default && t.enabled));
}

#[test]
fn av1_and_opus_in_webm_with_opus_delays() {
    let mkv = open("av1-opus.webm");
    assert_eq!(mkv.doc_type, DocType::WebM);
    // ffprobe: duration=1.008000
    assert_eq!(mkv.info.duration_ns, Some(1_008_000_000));
    assert_eq!(mkv.tracks[0].codec_id, "V_AV1");
    // ffprobe: extradata_size=17 (the AV1 configuration record)
    assert_eq!(mkv.tracks[0].codec_private.len(), 17);
    let opus = &mkv.tracks[1];
    assert_eq!(opus.codec_id, "A_OPUS");
    // ffprobe: sample_rate=48000, channels=1, extradata_size=19 (the OpusHead)
    let samples = opus.audio.as_ref().unwrap();
    assert_eq!(
        (samples.sampling_frequency, samples.channels),
        (48_000.0, 1)
    );
    assert_eq!(&opus.codec_private[..8], b"OpusHead");
    // Opus's 312-sample pre-skip at 48 kHz is 6.5 ms; its seek pre-roll is 80 ms (RFC 7845).
    assert_eq!(
        (opus.codec_delay_ns, opus.seek_pre_roll_ns),
        (6_500_000, 80_000_000)
    );
}

#[test]
fn hevc_marked_as_hdr10() {
    let mkv = open("hevc-hdr10.mkv");
    let track = &mkv.tracks[0];
    assert_eq!(track.codec_id, "V_MPEGH/ISO/HEVC");
    let picture = track.video.as_ref().unwrap();
    assert_eq!(picture.interlacing, Interlacing::Progressive);
    // ffprobe: color_transfer=smpte2084, color_primaries=bt2020, color_space=bt2020nc,
    // color_range=tv; in H.273's numbers 16, 9 and 9, and Matroska's range 1 (broadcast).
    let colour = picture.colour.unwrap();
    assert_eq!(
        (
            colour.transfer_characteristics,
            colour.primaries,
            colour.matrix_coefficients,
            colour.range
        ),
        (16, 9, 9, 1)
    );
}

#[test]
fn a_file_cut_anywhere_reads_or_fails_without_panicking() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-aac-srt.mkv");
    let whole = std::fs::read(path).unwrap();
    for len in 0..whole.len() {
        let result = read(&whole[..len], &Limits::default());
        // The track list ends well past the first hundred bytes, so a file cut that early
        // can't be read.
        if len < 100 {
            assert!(result.is_err(), "cut at {len}");
        }
    }
}
