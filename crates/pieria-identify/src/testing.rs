//! Files for the unit tests: committed ones, and a film made up of any size.

use std::io::Cursor;

use pieria_core::Limits;
use pieria_mkv::{AttachedFile, Contents, Frame, Lace, Writer};

use crate::{Depth, Report, identify};

/// A committed file of another crate's tests.
pub(crate) fn committed(path: &str) -> Vec<u8> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../");
    std::fs::read(format!("{root}{path}")).unwrap()
}

/// A Matroska film of a second a picture, each of `size` bytes, with sound until `sound`
/// seconds in and `attached` files.
pub(crate) fn film(seconds: i64, size: usize, sound: i64, attached: &[AttachedFile]) -> Vec<u8> {
    let limits = Limits::default();
    let source = committed("pieria-cli/tests/files/stills/mpeg2-keys-96x64.mkv");
    let tracks = pieria_mkv::read(&source[..], &limits).unwrap().tracks;
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let mut out = Writer::new(Cursor::new(Vec::new()), &contents, &limits).unwrap();
    for file in attached {
        out.attach(file).unwrap();
    }
    for second in 0..seconds {
        for (track, size) in [(1, size), (2, 100)] {
            if track == 2 && second >= sound {
                continue;
            }
            let frame = Frame {
                track,
                timestamp: second * 1000,
                keyframe: true,
                duration: Some(1000),
                lace: Lace { index: 0, count: 1 },
                discard_padding: None,
                additions: Vec::new(),
                data: vec![0x5A; size],
            };
            out.frame(frame).unwrap();
        }
    }
    out.finish().unwrap().into_inner()
}

/// The report on `data`, read at its start and end.
pub(crate) fn quick(data: &[u8]) -> Report {
    identify(data, None, Depth::StartAndEnd, &Limits::default()).unwrap()
}

/// The report on all of `data`.
pub(crate) fn full(data: &[u8]) -> Report {
    identify(data, None, Depth::Everything, &Limits::default()).unwrap()
}
