//! Describes the VP9 test files `pieria-cli`'s `tests/files/make.sh` made with ffmpeg and
//! libvpx, and checks each one's bit depth and colour, read from its first key frame with the
//! container's colour beside it, against what ffprobe reports for the same file, noted beside
//! each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

#[allow(dead_code, reason = "VP9 files have no audio for common::audio")]
mod common;

use common::{report, video};
use pieria_probe::{Codec, Colour, Hdr};

fn colour(primaries: u8, transfer: u8, matrix: u8, full_range: bool) -> Option<Colour> {
    Some(Colour {
        primaries,
        transfer,
        matrix,
        full_range: Some(full_range),
    })
}

#[test]
fn reads_vp9s_depth_and_colour_from_its_first_key_frame() {
    // ffprobe: pix_fmt, color_primaries, color_transfer, color_space, color_range; "unknown"
    // is H.273's 2, "tv" the narrow range and "pc" the full.
    let unknown = colour(2, 2, 2, false);
    for (name, bits, described, hdr) in [
        // yuv420p, unknown, unknown, unknown, tv
        ("vp9-altref-256x144.webm", 8, unknown, None),
        // yuv420p, unknown, unknown, unknown, tv; the MP4 copy has no `colr`, so all of it
        // comes from the frame
        ("vp9-altref-256x144.mp4", 8, unknown, None),
        // yuv420p, bt709, bt709, bt709, pc
        (
            "vp9-bt709-full-256x144.webm",
            8,
            colour(1, 1, 1, true),
            None,
        ),
        // yuv420p, unknown, unknown, bt709, pc: the MP4 copy has no `colr`, so the primaries
        // and transfer are unspecified
        ("vp9-bt709-full-256x144.mp4", 8, colour(2, 2, 1, true), None),
        // yuv420p10le, bt2020, smpte2084, bt2020nc, tv
        (
            "vp9-pq-256x144.webm",
            10,
            colour(9, 16, 9, false),
            Some(Hdr::Pq),
        ),
        (
            "vp9-pq-mastering-256x144.webm",
            10,
            colour(9, 16, 9, false),
            Some(Hdr::Pq),
        ),
        // yuv444p, unknown, unknown, unknown, tv
        ("vp9-four-four-four.webm", 8, unknown, None),
        // yuv420p12le, unknown, unknown, unknown, tv
        ("vp9-twelve-bit.webm", 12, unknown, None),
    ] {
        let r = report("pieria-cli", name);
        assert_eq!(r.streams[0].codec, Codec::Vp9, "{name}");
        let v = video(&r, 0);
        assert_eq!(v.bit_depth, Some(bits), "{name}");
        assert_eq!(v.colour, described, "{name}");
        assert_eq!(v.hdr, hdr, "{name}");
    }
}
