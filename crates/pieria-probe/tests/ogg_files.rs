//! Describes the Ogg test files `pieria-ogg`'s `tests/files/make.sh` made with ffmpeg, and checks
//! each field against what ffprobe reports for the same file, noted beside each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

#[allow(dead_code, reason = "Ogg files have no video for common::video")]
mod common;

use common::{audio, report};
use pieria_probe::speakers::{C, L, LFE1, LS, R, RS};
use pieria_probe::{Codec, Container};

#[test]
fn vorbis() {
    // ffprobe: vorbis, 44100 Hz, 2 channels, duration 0.500680, bit_rate 88247, not default
    let r = report("pieria-ogg", "vorbis.ogg");
    assert_eq!(r.container, Container::Ogg);
    assert_eq!(
        (r.duration_ns, r.bit_rate),
        (Some(500_680_272), Some(88_247))
    );
    assert_eq!(r.streams.len(), 1);
    assert_eq!(
        (r.streams[0].codec.clone(), r.streams[0].default),
        (Codec::Vorbis, false)
    );
    let a = audio(&r, 0);
    assert_eq!(
        (a.sample_rate, a.channels, a.speakers),
        (Some(44_100), Some(2), Some(L | R))
    );
    assert_eq!((a.bit_depth, a.encoder_delay), (None, None));
}

#[test]
fn opus_and_its_pre_skip() {
    // ffprobe: opus, 48000 Hz, mono, initial_padding 312, duration 0.506500: ffprobe counts the
    // pre-skip in, where RFC 7845 (4) takes it out, so the report's is 312 samples shorter.
    let r = report("pieria-ogg", "opus.opus");
    assert_eq!(r.duration_ns, Some(500_000_000));
    assert_eq!(r.streams[0].codec, Codec::Opus);
    let a = audio(&r, 0);
    assert_eq!(
        (a.sample_rate, a.channels, a.encoder_delay),
        (Some(48_000), Some(1), Some(312))
    );
    // ffprobe: opus, 6 channels, 5.1, initial_padding 312, duration 0.306500
    let r = report("pieria-ogg", "opus-51.opus");
    let a = audio(&r, 0);
    assert_eq!(
        (a.channels, a.speakers),
        (Some(6), Some(L | R | C | LS | RS | LFE1))
    );
    assert_eq!(r.duration_ns, Some(300_000_000));
}

#[test]
fn flac_in_ogg() {
    // ffprobe: flac, 48000 Hz, mono, 16 bits, duration 0.300000, bit_rate 143013
    let r = report("pieria-ogg", "flac.oga");
    assert_eq!(
        (r.duration_ns, r.bit_rate),
        (Some(300_000_000), Some(143_013))
    );
    assert_eq!(r.streams[0].codec, Codec::Flac);
    let a = audio(&r, 0);
    assert_eq!(
        (a.sample_rate, a.channels, a.bit_depth),
        (Some(48_000), Some(1), Some(16))
    );
    assert_eq!(a.speakers, Some(C));
}

#[test]
fn two_streams_side_by_side() {
    // ffprobe: two opus streams, ids 0 and 1, durations 0.506500 and 0.406500 with the pre-skip
    let r = report("pieria-ogg", "two-streams.opus");
    assert_eq!(r.streams.len(), 2);
    assert_eq!((r.streams[0].id, r.streams[1].id), (0, 1));
    assert_eq!((r.streams[0].index, r.streams[1].index), (0, 1));
    assert_eq!(r.duration_ns, Some(500_000_000));
}

#[test]
fn a_chained_file_lasts_as_long_as_its_links() {
    // ffprobe lists the first link's stream and gives the second link's last granule position
    // over the first link's rate as the duration, 0.300408; the links play for 0.500680 and
    // 0.300408, both at 44100 Hz.
    let r = report("pieria-ogg", "chained.ogg");
    assert_eq!(r.streams.len(), 1);
    assert_eq!(r.duration_ns, Some(500_680_272 + 300_408_163));
}
