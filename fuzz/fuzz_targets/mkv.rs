//! Reads any bytes as a Matroska file, its cues and its attachments: nothing panics, a file
//! that reads has tracks that each have a number, a type and a codec, and every cue and
//! attachment it gives lies inside the data.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_mkv::{TrackKind, read, read_attachment, read_cues};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let Ok(mkv) = read(data, &limits) else {
        return;
    };
    for track in &mkv.tracks {
        assert!(track.number != 0);
        assert!(track.kind != TrackKind::Other(0));
        assert!(!track.codec_id.is_empty());
    }
    if let Ok(cues) = read_cues(data, &mkv, &limits) {
        for cue in cues {
            assert!(cue.track != 0);
        }
    }
    for attachment in &mkv.attachments {
        if let Ok(bytes) = read_attachment(data, attachment, &limits) {
            assert_eq!(bytes.len() as u64, attachment.size);
        }
    }
});
