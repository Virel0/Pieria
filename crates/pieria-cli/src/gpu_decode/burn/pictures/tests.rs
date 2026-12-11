use std::sync::Arc;

use pieria_core::Limits;
use pieria_gpu::picture::burn::{Bitmap, Overlays};
use pieria_subs::styles::YcbcrMatrix;

use super::super::testing::{Subtitle, crates, matroska, saved};
use super::super::{Burner, Kind, Script, Timing};

fn segment(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&(body.len() as u16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// A PGS display set on a 64 × 32 frame: an epoch showing a 16 × 8 white object at (8, 4), or
/// showing nothing.
pub(crate) fn display_set(shown: bool) -> Vec<u8> {
    if !shown {
        let pcs = [0, 64, 0, 32, 0x10, 0, 1, 0x80, 0, 0, 0];
        return [segment(0x16, &pcs), segment(0x80, &[])].concat();
    }
    let pcs = [
        0, 64, 0, 32, 0x10, 0, 0, 0x80, 0, 0, 1, 0, 7, 0, 0, 0, 8, 0, 4,
    ];
    let pds = [0, 0, 1, 235, 128, 128, 255];
    let mut ods = vec![0, 7, 0, 0xC0, 0, 0, 0, 0, 16, 0, 8];
    ods.extend((0..8).flat_map(|_| [0, 0x80 | 16, 1, 0, 0]));
    let length = (ods.len() - 7) as u32;
    ods[4..7].copy_from_slice(&length.to_be_bytes()[1..]);
    [
        segment(0x16, &pcs),
        segment(0x14, &pds),
        segment(0x15, &ods),
        segment(0x80, &[]),
    ]
    .concat()
}

/// A PGS track: a picture at 1 s, lasting `duration_ms` or until the screen is cleared at 2 s.
fn pgs(duration_ms: Option<u64>) -> Subtitle {
    Subtitle {
        codec_id: "S_HDMV/PGS",
        private: Vec::new(),
        default_duration_ns: None,
        blocks: vec![
            (1_000, duration_ms, display_set(true)),
            (2_000, None, display_set(false)),
        ],
    }
}

/// A burner for the first subtitle stream of `mkv`, pictures a quarter of a second apart.
fn burned(name: &str, mkv: &[u8]) -> Burner {
    let script = Script::read_stream(&saved(name, mkv), None, None, &Limits::default()).unwrap();
    assert!(matches!(script.kind, Kind::Pictures(_)));
    assert_eq!(script.ycbcr, YcbcrMatrix::Video, "coded as the video is");
    Burner::new(script, Timing::Rate((1, 4)))
}

fn places(bitmaps: &[Bitmap]) -> Vec<[i64; 4]> {
    bitmaps
        .iter()
        .map(|b| [b.x.into(), b.y.into(), b.width.into(), b.height.into()])
        .collect()
}

#[test]
fn shows_each_pgs_picture_from_its_time_until_the_next() {
    let mut burner = burned("pgs.mkv", &matroska(None, &pgs(None), &[]));
    assert!(burner.bitmaps(3, [64, 32]).unwrap().is_empty(), "0.75 s");
    let first = burner.bitmaps(4, [64, 32]).unwrap();
    assert_eq!(places(&first), [[8, 4, 16, 8]]);
    assert!(first[0].pixels.iter().all(|&b| b == 255), "opaque white");
    assert_eq!(first[0].alpha, 255);
    // Drawn once while it shows, so the GPU uploads it once.
    let later = burner.bitmaps(7, [64, 32]).unwrap();
    assert!(Arc::ptr_eq(&first[0].pixels, &later[0].pixels));
    assert!(
        burner.bitmaps(8, [64, 32]).unwrap().is_empty(),
        "cleared at 2 s"
    );
    // Asked for an earlier time, it decodes again from the start.
    assert_eq!(
        places(&burner.bitmaps(5, [64, 32]).unwrap()),
        [[8, 4, 16, 8]]
    );
}

#[test]
fn times_pictures_from_the_videos_first_picture() {
    let mut burner = burned("pgs-video.mkv", &matroska(Some(500), &pgs(None), &[]));
    assert!(burner.bitmaps(1, [64, 32]).unwrap().is_empty(), "0.75 s");
    assert_eq!(burner.bitmaps(2, [64, 32]).unwrap().len(), 1, "1 s");
    assert!(burner.bitmaps(6, [64, 32]).unwrap().is_empty(), "2 s");
}

#[test]
fn ends_a_picture_at_its_block_duration() {
    let mut burner = burned("pgs-duration.mkv", &matroska(None, &pgs(Some(500)), &[]));
    assert_eq!(burner.bitmaps(5, [64, 32]).unwrap().len(), 1, "1.25 s");
    assert!(burner.bitmaps(6, [64, 32]).unwrap().is_empty(), "1.5 s");
    // A track's DefaultDuration stands in for a missing BlockDuration.
    let mut track = pgs(None);
    track.default_duration_ns = Some(250_000_000);
    let mut burner = burned("pgs-default.mkv", &matroska(None, &track, &[]));
    assert_eq!(burner.bitmaps(4, [64, 32]).unwrap().len(), 1, "1 s");
    assert!(burner.bitmaps(5, [64, 32]).unwrap().is_empty(), "1.25 s");
}

#[test]
fn fits_the_pictures_frame_to_the_output_and_passes_over_damaged_packets() {
    let mut track = pgs(None);
    track
        .blocks
        .insert(1, (1_500, None, vec![0x16, 0xFF, 0xFF, 1]));
    let mut burner = burned("pgs-fit.mkv", &matroska(None, &track, &[]));
    // 64 × 32 on 176 × 144: 176 × 88 on the bottom edge, 56 down; the object, 2.75 times its
    // size, reaches two source pixels further each way through the filter.
    let fitted = burner.bitmaps(4, [176, 144]).unwrap();
    assert_eq!(places(&fitted), [[16, 61, 56, 34]]);
    assert_eq!(burner.bitmaps(6, [176, 144]).unwrap().len(), 1, "1.5 s");
    assert!(burner.bitmaps(8, [176, 144]).unwrap().is_empty());
}

/// A VobSub unit of one line two pixels wide, in colour 1, started and never stopped.
fn unit() -> Vec<u8> {
    let controls = [
        0, 0, 0, 6, 0x01, 0x03, 0x00, 0x10, 0x04, 0x00, 0xF0, 0x05, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x06, 0, 4, 0, 4, 0xFF,
    ];
    let mut data = vec![0, 0, 0, 6, 0x9D, 0];
    data.extend_from_slice(&controls);
    let size = data.len() as u16;
    data[..2].copy_from_slice(&size.to_be_bytes());
    data
}

#[test]
fn draws_a_vobsub_track_with_its_idx_settings() {
    let track = Subtitle {
        codec_id: "S_VOBSUB",
        private: b"size: 64x32\npalette: ff0000, 00ff00\n".to_vec(),
        default_duration_ns: None,
        blocks: vec![(1_000, Some(500), unit())],
    };
    let mut burner = burned("vobsub.mkv", &matroska(None, &track, &[]));
    assert!(burner.bitmaps(3, [64, 32]).unwrap().is_empty());
    let shown = burner.bitmaps(4, [64, 32]).unwrap();
    assert_eq!(places(&shown), [[0, 0, 2, 1]]);
    assert_eq!(
        &*shown[0].pixels,
        [0, 255, 0, 255, 0, 255, 0, 255],
        "the palette's green"
    );
    assert!(
        burner.bitmaps(6, [64, 32]).unwrap().is_empty(),
        "its block's duration"
    );
}

#[test]
fn draws_a_dvb_track() {
    // ffmpeg's DVB encoding of `pieria-subs`'s PGS test stream, from 0: two rectangles at first,
    // nothing from 3.5 s to 5 s.
    let mkv = std::fs::read(crates().join("pieria-subs/tests/files/dvb.mkv")).unwrap();
    let mut burner = burned("dvb.mkv", &mkv);
    let shown = burner.bitmaps(0, [1280, 720]).unwrap();
    assert_eq!(shown.len(), 2);
    assert!(shown.iter().all(|b| {
        b.x >= 0 && b.y >= 0 && b.x as u32 + b.width <= 1280 && b.y as u32 + b.height <= 720
    }));
    assert!(
        burner.bitmaps(15, [1280, 720]).unwrap().is_empty(),
        "3.75 s"
    );
}
