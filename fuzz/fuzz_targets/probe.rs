//! Describes any bytes as a media file: nothing panics, a report that comes back carries the
//! current schema and its streams numbered in order, and its JSON, as the command line prints
//! it, reads back as the same report.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_probe::{SCHEMA, probe};

fuzz_target!(|data: &[u8]| {
    let Ok(report) = probe(data, &Limits::default()) else {
        return;
    };
    assert_eq!(report.schema, SCHEMA);
    for (i, stream) in report.streams.iter().enumerate() {
        assert_eq!(stream.index, i);
    }
    let json = serde_json::to_string(&report).expect("a report always serializes");
    let back: pieria_probe::Report = serde_json::from_str(&json).expect("its JSON reads back");
    assert_eq!(back, report);
});
