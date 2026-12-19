//! Describes any bytes as a media file and lists its keyframes: nothing panics, a report that
//! comes back carries the current schema, its streams numbered in order and its tags' names in
//! lower case, its JSON, as the command line prints it, reads back as the same report, and
//! keyframes come in presentation order.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_probe::{SCHEMA, keyframes, probe};

fuzz_target!(|data: &[u8]| {
    if let Ok(list) = keyframes(data, &Limits::default(), None) {
        assert!(
            list.keyframes
                .windows(2)
                .all(|w| w[0].pts_ns <= w[1].pts_ns)
        );
    }
    let Ok(report) = probe(data, &Limits::default()) else {
        return;
    };
    assert_eq!(report.schema, SCHEMA);
    for (i, stream) in report.streams.iter().enumerate() {
        assert_eq!(stream.index, i);
    }
    assert!(report.tags.keys().all(|name| *name == name.to_lowercase()));
    let json = serde_json::to_string(&report).expect("a report always serializes");
    let back: pieria_probe::Report = serde_json::from_str(&json).expect("its JSON reads back");
    assert_eq!(back, report);
    // Attachments and pictures are numbered on from the streams, in order.
    for (i, a) in report.attachments.iter().enumerate() {
        assert_eq!(a.index, report.streams.len() + i);
    }
});
