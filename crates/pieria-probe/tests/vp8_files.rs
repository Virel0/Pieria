//! Describes the VP8 test files `pieria-cli`'s `tests/files/make.sh` made with ffmpeg and libvpx, as
//! ffprobe does.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

#[allow(dead_code, reason = "not every helper is used here")]
mod common;

use common::{report, video};
use pieria_probe::{Chroma, Codec};

#[test]
fn describes_vp8_and_the_vorbis_beside_it() {
    // ffprobe: vp8, profile 0, 96x64, yuv420p, 25/1; vorbis, 2 channels.
    let report = report("pieria-cli", "vp8-vorbis-96x64.webm");
    assert_eq!(report.streams[0].codec, Codec::Vp8);
    assert_eq!(report.streams[1].codec, Codec::Vorbis);
    let v = video(&report, 0);
    assert_eq!((v.width, v.height), (96, 64));
    assert_eq!((v.profile, v.profile_name), (Some(0), None));
    assert_eq!((v.bit_depth, v.chroma), (Some(8), Some(Chroma::Yuv420)));
    assert_eq!(v.frame_rate, Some((25, 1)));
}
