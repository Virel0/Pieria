//! Reads any bytes as an MPEG program stream, alone and joined to themselves, then every
//! stream's packets, and describes them: nothing panics, each stream is listed once, starts no
//! later than its latest time and with its own packets, and a walk gives each listed stream's
//! packets in file order, inside the data and no larger than it. The report has the same
//! streams, numbered in order.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_probe::{Container, probe};
use pieria_ts::ps::{each_chunk, read};

fuzz_target!(|data: &[u8]| {
    check(data);
    if data.len() < 1 << 16 {
        check(&[data, data].concat());
    }
});

fn check(data: &[u8]) {
    let limits = Limits::default();
    let Ok(ps) = read(data, &limits) else {
        return;
    };
    assert!(!ps.streams.is_empty());
    for (i, stream) in ps.streams.iter().enumerate() {
        assert!(ps.streams[..i].iter().all(|s| s.id != stream.id));
        assert!(stream.first.iter().all(|p| p.pid == stream.id));
        assert!((1..=8).contains(&stream.first.len()));
        assert!(stream.last_len <= data.len());
        let mut last = None;
        let mut seen = 0;
        let whole = each_chunk(data, &ps, stream.id, |c| {
            assert!(last.is_none_or(|at| at < c.offset));
            assert!((c.offset as usize) < data.len() && c.data.len() < data.len());
            last = Some(c.offset);
            seen += 1;
            Ok(ControlFlow::Continue(()))
        });
        assert!(whole.is_err() || seen >= stream.first.len());
    }
    if let Ok(report) = probe(data, &limits) {
        assert_eq!(report.container, Container::MpegPs);
        assert_eq!(report.streams.len(), ps.streams.len());
        for (i, (s, of)) in report.streams.iter().zip(&ps.streams).enumerate() {
            assert_eq!((s.index, s.id), (i, u64::from(of.id)));
        }
    }
}
