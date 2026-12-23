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
use pieria_core::Limits;
use pieria_probe::{Chroma, Codec, Colour, Details, Hdr, Video, probe};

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

#[test]
fn describes_vp9_in_mp4_as_in_webm() {
    // ffprobe: profile and pix_fmt, the same for both files of each pair.
    for (name, in_mp4, profile, profile_name, chroma) in [
        // Profile 0, yuv420p
        (
            "vp9-altref-256x144",
            "vp9-altref-256x144",
            0,
            "Profile 0",
            Chroma::Yuv420,
        ),
        // Profile 0, yuv420p, with `colr`
        (
            "vp9-bt709-full-256x144",
            "vp9-bt709-full-colr-256x144",
            0,
            "Profile 0",
            Chroma::Yuv420,
        ),
        // Profile 2, yuv420p10le
        (
            "vp9-pq-mastering-256x144",
            "vp9-pq-mastering-256x144",
            2,
            "Profile 2",
            Chroma::Yuv420,
        ),
        // Profile 1, yuv444p
        (
            "vp9-four-four-four",
            "vp9-four-four-four",
            1,
            "Profile 1",
            Chroma::Yuv444,
        ),
    ] {
        let webm = report("pieria-cli", &format!("{name}.webm"));
        let mp4 = report("pieria-cli", &format!("{in_mp4}.mp4"));
        let (webm, mp4) = (video(&webm, 0), video(&mp4, 0));
        for v in [webm, mp4] {
            assert_eq!(v.profile, Some(profile), "{name}");
            assert_eq!(v.profile_name, Some(profile_name), "{name}");
            assert_eq!(v.chroma, Some(chroma), "{name}");
            // ffprobe gives none (-99), though `vpcC` has a level.
            assert_eq!(v.level, None, "{name}");
        }
        assert_eq!(
            (mp4.bit_depth, mp4.colour, mp4.hdr),
            (webm.bit_depth, webm.colour, webm.hdr),
            "{name}"
        );
    }
}

/// `vp9-pq-mastering-256x144.mp4` with its atoms `renamed` to `free`, and its first frame
/// spoilt if not `whole`, as the probe describes it.
fn patched(renamed: &[&[u8; 4]], whole: bool) -> Video {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-cli/tests/files/vp9-pq-mastering-256x144.mp4");
    let mut data = std::fs::read(path).unwrap();
    let find = |data: &[u8], kind: &[u8; 4]| data.windows(4).position(|w| w == kind).unwrap();
    for kind in renamed {
        let at = find(&data, kind);
        data[at..at + 4].copy_from_slice(b"free");
    }
    if !whole {
        // The first chunk's offset, after `stco`'s version, flags and count.
        let at = find(&data, b"stco") + 12;
        let first = u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
        data[first as usize] = 0;
    }
    let report = probe(data.as_slice(), &Limits::default()).unwrap();
    match &report.streams[0].details {
        Details::Video(v) => v.clone(),
        other => panic!("not video: {other:?}"),
    }
}

#[test]
fn takes_vp9s_colour_from_its_configuration_record_without_colr() {
    let pq = (colour(9, 16, 9, false), Some(Hdr::Pq));
    // ffprobe: bt2020, smpte2084, bt2020nc, tv with either atom.
    for renamed in [&[][..], &[b"colr"], &[b"vpcC"]] {
        let v = patched(renamed, true);
        assert_eq!((v.colour, v.hdr), pq, "{renamed:?}");
    }
    // ffprobe: unknown, unknown, bt2020nc, tv with neither.
    let v = patched(&[b"colr", b"vpcC"], true);
    assert_eq!((v.colour, v.hdr), (colour(2, 2, 9, false), None));
    // A first frame that doesn't read: ffprobe gives Profile 2 and the same colour, and no
    // pix_fmt, which the record has.
    let v = patched(&[b"colr"], false);
    assert_eq!((v.colour, v.hdr), pq);
    assert_eq!(
        (v.profile, v.bit_depth, v.chroma),
        (Some(2), Some(10), Some(Chroma::Yuv420))
    );
    let v = patched(&[b"colr", b"vpcC"], false);
    assert_eq!(
        (v.profile, v.bit_depth, v.chroma, v.colour),
        (None, None, None, None)
    );
}
