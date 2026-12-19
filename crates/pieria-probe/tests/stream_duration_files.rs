//! Each stream's duration, checked against what ffprobe gives for the same committed files:
//! its stream duration, or for Matroska its tracks' `DURATION` tags.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

#[allow(
    dead_code,
    reason = "durations need neither common::video nor common::audio"
)]
mod common;

use common::report;

/// Checks each stream's duration against ffprobe's, given in microseconds as it prints them
/// (`None` where it gives none), allowing for its rounding to a microsecond.
fn check(crate_name: &str, name: &str, ffprobe: &[Option<u64>]) {
    let r = report(crate_name, name);
    assert_eq!(r.streams.len(), ffprobe.len(), "{name}");
    for (stream, want) in r.streams.iter().zip(ffprobe) {
        let got = stream.duration_ns;
        match (got, want) {
            (Some(ns), Some(us)) => assert!(
                (ns / 1000).abs_diff(*us) <= 1,
                "{name} stream {}: {ns} ns, ffprobe {us} µs",
                stream.index
            ),
            (got, want) => assert_eq!(got, want.map(|us| us * 1000), "{name} {}", stream.index),
        }
    }
}

#[test]
fn matroska_tracks_last_as_their_duration_tags_say() {
    // ffprobe's DURATION tags: 00:00:01.000000000, 00:00:01.021000000, 00:00:01.000000000.
    check(
        "pieria-mkv",
        "h264-aac-srt.mkv",
        &[Some(1_000_000), Some(1_021_000), Some(1_000_000)],
    );
}

#[test]
fn mp4_tracks_last_as_ffprobe_says() {
    check(
        "pieria-mp4",
        "h264-aac-text.mp4",
        &[Some(1_000_000), Some(1_000_000), Some(1_000_000)],
    );
    // Fragments past the movie atom's samples.
    check(
        "pieria-mp4",
        "h264-aac-fragmented.mp4",
        &[Some(2_000_000), Some(2_083_333)],
    );
    // An edit list that skips the encoder's priming: 0.5 s shown of 0.628 s of media.
    check("pieria-audio", "aac.m4a", &[Some(500_000)]);
    // Video whose edit outlasts its media (1.25 s), and audio whose edit is shorter.
    check(
        "pieria-remux",
        "h264-languages.mp4",
        &[Some(1_167_000), Some(1_002_833), Some(1_002_833)],
    );
}

#[test]
fn transport_streams_last_from_their_first_to_their_last_packet() {
    check(
        "pieria-ts",
        "h264-aac.ts",
        &[Some(2_000_000), Some(1_834_667)],
    );
    check(
        "pieria-ts",
        "hevc-ac3.m2ts",
        &[Some(2_000_000), Some(1_824_000)],
    );
    // Subtitles end at their last packet's time.
    check("pieria-subs", "dvb.ts", &[Some(11_000_000)]);
}

#[test]
fn ogg_avi_and_raw_streams_last_as_ffprobe_says() {
    check("pieria-ogg", "vorbis.ogg", &[Some(500_680)]);
    check("pieria-ogg", "flac.oga", &[Some(300_000)]);
    // ffprobe's 0.506500 s counts Opus's pre-skip of 312 samples at 48 kHz in, 6.5 ms that
    // aren't played (RFC 7845, 4); the file's duration leaves it out, and so does the stream's.
    check("pieria-ogg", "opus.opus", &[Some(506_500 - 6_500)]);
    check(
        "pieria-avi",
        "absolute-index.avi",
        &[Some(480_000), Some(600_816)],
    );
    check("pieria-audio", "flac.flac", &[Some(500_000)]);
    check("pieria-audio", "pcm.wav", &[Some(500_000)]);
}
