//! Where each block's own time in its container puts it: where the count of samples does, in a
//! file that lost nothing.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_audio::{Audio, Timed};
use pieria_core::Limits;

/// Each block's length, rate and place by its time, from `from_ns` on.
fn blocks(name: &str, from_ns: Option<u64>) -> Vec<(usize, u32, Option<Timed>)> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let source = std::fs::File::open(path.join(name)).unwrap();
    let mut blocks = Vec::new();
    let limits = Limits::default();
    pieria_audio::each_block_timed(&source, None, &limits, from_ns, |audio, _, timed| {
        let rate = match audio {
            Audio::Int(b) => b.sample_rate,
            Audio::Float(b) => b.sample_rate,
        };
        blocks.push((audio.len(), rate, timed));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    blocks
}

/// How far `timed` puts a block of `rate` Hz from sample `count`, in milliseconds.
fn off(timed: Timed, count: usize, rate: u32) -> f64 {
    (timed.at - count as f64).abs() * 1000.0 / f64::from(rate)
}

#[test]
fn an_undamaged_files_times_are_where_its_samples_are() {
    for name in [
        "aac-7.1.m4a",
        "aac-apple-hev2.m4a",
        "aac-apple-lc-frag.m4a",
        "aac-he-mono.ts",
        "aac-he.mka",
        "aac-latm.mka",
        "aac.m4a",
        "aac.mka",
        "aac.ts",
        "ac3-90k.mp4",
        "ac3.mka",
        "ac3.ts",
        "dts.mka",
        "dts.mp4",
        "dts.ts",
        "eac3.mka",
        "eac3.mp4",
        "eac3.ts",
        "flac.mka",
        "flac.mp4",
        "latm-dvb-aac.ts",
        "latm-lc.ts",
        "mp2.mka",
        "mp2.ts",
        "mp3-22k.mp4",
        "mp3.mka",
        "mp3.ts",
        "opus-255.mka",
        "opus-5.1.ts",
        "opus.mp4",
        "opus.webm",
        "pcm.m2ts",
        "pcm.mka",
        "truehd.mka",
        "truehd.mp4",
        "vorbis.mka",
        "wavpack.mka",
        "window-aac-late.mkv",
        "xll-core.mka",
    ] {
        let (mut count, mut stated) = (0, 0);
        let blocks = blocks(name, None);
        for (n, &(len, rate, timed)) in blocks.iter().enumerate() {
            if let Some(timed) = timed {
                // Matroska's millisecond, and a transport stream's rounding.
                let off = off(timed, count, rate);
                assert!(off <= 1.0 + 1e-6, "{name}: block {n}: {off} ms off");
                stated += 1;
            }
            count += len;
        }
        assert!(stated > 1, "{name}: {stated} of {}", blocks.len());
    }
}

#[test]
fn a_decode_from_midway_gives_the_same_places() {
    // Late in the second, sound starts a while after the file does: places count from the sound.
    for name in ["pcm-ramp.mka", "pcm-ramp-late.mp4", "pcm-ramp.mp4"] {
        let full = blocks(name, None);
        let later = blocks(name, Some(4_000_000_000));
        assert!(later.len() < full.len(), "{name}: read from the start");
        assert!(full.ends_with(&later), "{name}");
    }
}

#[test]
fn a_codecs_frames_count_from_before_the_delay_dropped() {
    // Opus's pre-skip, and none.
    for (name, from) in [("opus.webm", -312.0), ("flac.mka", 0.0)] {
        for (_, _, timed) in blocks(name, None) {
            assert_eq!(timed.unwrap().frames_from, Some(from), "{name}");
        }
    }
    // A transport stream's packets may start anywhere.
    assert_eq!(blocks("ac3.ts", None)[0].2.unwrap().frames_from, None);
}

#[test]
fn a_file_without_times_gives_none() {
    for name in ["ac3.ac3", "pcm.wav", "pcm.mov"] {
        assert!(blocks(name, None).iter().all(|b| b.2.is_none()), "{name}");
    }
}

#[test]
fn a_time_is_the_shorter_way_round_the_clock() {
    let wrap = 1 << 33;
    let at = |pts, first| Timed::by_pts(pts, first, 48_000).at;
    assert_eq!(at(9000 + 90_000, 9000), 48_000.0);
    assert_eq!(at(9000 - 900, 9000), -480.0);
    assert_eq!(at(450, wrap - 450), 480.0);
    assert_eq!(at(wrap - 450, 450), -480.0);
}
