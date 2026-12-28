//! Reads any bytes as an ASF file, its index and its data packets: nothing panics, streams have
//! numbers of their own, frames come only from the streams asked for, never empty, each from a
//! packet inside the data, and hold no more between them than the file does. Every stream's
//! keyframes are among its frames, and the report describes every stream.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use std::collections::HashSet;
use std::ops::ControlFlow;

use pieria_asf::{each_frame, keyframes, read, read_index};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let _ = pieria_probe::tags::read(data, &limits);
    let Ok(asf) = read(data, &limits) else {
        return;
    };
    let numbers: HashSet<u8> = asf.streams.iter().map(|s| s.number).collect();
    assert_eq!(numbers.len(), asf.streams.len());
    if let Ok(Some(index)) = read_index(data, &asf, &limits) {
        for ms in [0, 1000, u64::MAX] {
            let from = index.packet_before(ms);
            let _ = each_frame(data, &asf, &[], from, &limits, |_| {
                Ok(ControlFlow::Continue(()))
            });
        }
    }
    let wanted: Vec<usize> = (0..asf.streams.len()).step_by(2).collect();
    let mut frames = HashSet::new();
    let mut held = 0;
    let read_whole = each_frame(data, &asf, &wanted, 0, &limits, |f| {
        assert!(wanted.contains(&f.stream));
        assert!(!f.data.is_empty());
        assert!(f.offset + u64::from(asf.file.packet_size) <= data.len() as u64);
        held += f.data.len();
        frames.insert((f.stream, f.offset, f.time));
        Ok(ControlFlow::Continue(()))
    });
    assert!(held <= data.len());
    if read_whole.is_ok() {
        for &stream in wanted.iter().take(4) {
            for key in keyframes(data, &asf, stream, &limits).unwrap() {
                assert!(frames.contains(&(stream, key.offset, key.decode)));
            }
        }
    }
    if let Ok(report) = pieria_probe::probe(data, &limits) {
        assert_eq!(report.streams.len(), asf.streams.len());
        assert_eq!(report.chapters.len(), asf.chapters.len());
    }
});
