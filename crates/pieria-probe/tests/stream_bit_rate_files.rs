//! Each stream's bit rate, checked against ffprobe's stream `bit_rate` for the same committed
//! files (`bit-rates-ffprobe.txt`): MP4 tracks' samples over their duration, the rates AC-3,
//! E-AC-3 and DTS frames name, PCM's, MPEG audio's first frame in Matroska and AVI, AVI's
//! average bytes a second, and Vorbis's nominal rate.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

#[allow(dead_code, reason = "details aren't looked at")]
mod common;

use common::report;

/// Streams whose rate ffprobe estimates from the packets it reads, where Pieria gives none:
/// AAC in a transport stream.
const ESTIMATED: &[(&str, usize)] = &[("pieria-ts/tests/files/h264-aac.ts", 1)];

#[test]
fn gives_the_bit_rates_ffprobe_gives() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/bit-rates-ffprobe.txt"),
    )
    .unwrap();
    let mut checked = 0;
    for line in text.lines() {
        let mut fields = line.split(' ');
        let path = fields.next().unwrap();
        let r = match path.split_once("/tests/files/") {
            Some((crate_name, name)) => report(crate_name, name),
            None => report("pieria-probe", path),
        };
        let want: Vec<Option<u64>> = fields.map(|f| f.parse().ok()).collect();
        assert_eq!(r.streams.len(), want.len(), "{path}");
        for (stream, want) in r.streams.iter().zip(want) {
            if ESTIMATED.contains(&(path, stream.index)) {
                assert_eq!(stream.bit_rate, None, "{path} {}", stream.index);
            } else {
                assert_eq!(stream.bit_rate, want, "{path} {}", stream.index);
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 37);
}

#[test]
fn takes_mp4_rates_over_a_media_header_that_ends_first() {
    // The samples last 1 s; the media header says 0.75 s, and ffprobe divides by that.
    let r = report("pieria-probe", "bit-rates-short-header.mp4");
    assert_eq!(r.streams[0].bit_rate, Some(30_528));
}

#[test]
fn takes_pcm_rates_from_its_format_whatever_its_sample_size() {
    // 16-bit stereo at 48 kHz in QuickTime, its sample size given as 1, not 4: ffprobe gives
    // the format's rate, not the samples' bytes over their duration.
    let r = report("pieria-probe", "bit-rates-pcm-size1.mov");
    assert_eq!(r.streams[0].bit_rate, Some(1_536_000));
}
