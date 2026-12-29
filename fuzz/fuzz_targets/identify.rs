//! Says what any bytes are, reading the start and end and reading everything, named as a film
//! and as subtitles: nothing panics, bytes in memory always give a report, its size and schema
//! are right, and its JSON reads back as the same report.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_identify::{Depth, Report, SCHEMA, identify};

fuzz_target!(|data: &[u8]| {
    for (depth, extension) in [(Depth::StartAndEnd, "mkv"), (Depth::Everything, "srt")] {
        let report = identify(data, Some(extension), depth, &Limits::default())
            .expect("bytes in memory can always be read");
        assert_eq!((report.schema, report.read), (SCHEMA, depth));
        assert_eq!(report.size, data.len() as u64);
        let json = serde_json::to_string(&report).expect("a report always serializes");
        let back: Report = serde_json::from_str(&json).expect("its JSON reads back");
        assert_eq!(back, report);
    }
});
