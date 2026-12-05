//! Describes any bytes as a media file: nothing panics, and a report that comes back carries the
//! current schema and its streams numbered in order.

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
});
