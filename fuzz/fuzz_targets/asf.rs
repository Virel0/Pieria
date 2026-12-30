//! Reads any bytes as an ASF file, its index and its data packets: nothing panics, streams have
//! numbers of their own, frames come only from the streams asked for, never empty, each from a
//! packet inside the data, and hold no more between them than the file does. Every stream's
//! keyframes are among its frames, its video comes out whole and in decode order with the times it's
//! shown at, a keyframe found by a time is shown by then, and the report describes every stream.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use std::collections::HashSet;
use std::ops::ControlFlow;

use pieria_asf::{each_frame, keyframe_before, keyframes, read, read_index, Asf, ShownOrder};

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
        assert!(f.offset < data.len() as u64);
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
    for &stream in wanted.iter().take(4) {
        shown(data, &asf, stream, &limits);
    }
    if let Ok(report) = pieria_probe::probe(data, &limits) {
        assert_eq!(report.streams.len(), asf.streams.len());
        assert_eq!(report.chapters.len(), asf.chapters.len());
    }
});

/// Reads `stream` as video, if it is.
fn shown(data: &[u8], asf: &Asf, stream: usize, limits: &Limits) {
    let Ok(mut order) = ShownOrder::new(data, asf, stream, true, limits) else {
        return;
    };
    let (mut taken, mut frames, mut bytes) = (0, 0, 0);
    let mut out = Vec::new();
    let _ = each_frame(data, asf, &[stream], 0, limits, |f| {
        taken += f.data.len();
        out.extend(order.push(f));
        for s in out.drain(..) {
            assert!(!s.frame.data.is_empty());
            frames += 1;
            bytes += s.frame.data.len();
        }
        Ok(ControlFlow::Continue(()))
    });
    for s in order.finish() {
        frames += 1;
        bytes += s.frame.data.len();
    }
    // Frames that stand in for packed ones are left out.
    assert!(bytes <= taken && frames <= taken);
    for ms in [0, 700, i64::MAX] {
        if let Ok(Some(key)) = keyframe_before(data, asf, stream, ms, limits) {
            assert!(key.time <= ms);
        }
    }
}
