//! Reads any bytes as a Matroska file: nothing panics, and a file that reads has tracks that
//! each have a number, a type and a codec.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_mkv::{TrackKind, read};

fuzz_target!(|data: &[u8]| {
    if let Ok(mkv) = read(data, &Limits::default()) {
        for track in &mkv.tracks {
            assert!(track.number != 0);
            assert!(track.kind != TrackKind::Other(0));
            assert!(!track.codec_id.is_empty());
        }
    }
});
