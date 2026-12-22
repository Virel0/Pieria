//! Describes any bytes as a media file, lists its keyframes and its packets within stretches
//! taken from its first bytes: nothing panics, a packet list's JSON reads back the same, a
//! report that comes back carries the current schema, its streams numbered in order and its
//! tags' names in lower case, its JSON, as the command line prints it, reads back as the same
//! report, and keyframes come in presentation order.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_probe::{End, Interval, SCHEMA, keyframes, packets, probe};

fuzz_target!(|data: &[u8]| {
    // Feed arbitrary directory entries past a valid DTS-HD file signature.
    // Also wrap a mutated first presentation and frame to reach both readers.
    let mut file = b"DTSHDHDR".to_vec();
    file.extend(16u64.to_be_bytes());
    file.extend([0; 16]);
    let prefix = &data[..data.len().min(65536)];
    file.extend(prefix);
    let _ = probe(&file, &Limits::default());
    if let Some((timing, payload)) = prefix.split_at_checked(12) {
        file.truncate(32);
        file.extend(b"AUPR-HDR");
        file.extend(12u64.to_be_bytes());
        file.extend(timing);
        file.extend(b"STRMDATA");
        file.extend((payload.len() as u64).to_be_bytes());
        file.extend(payload);
        if let Ok(r) = probe(&file, &Limits::default()) {
            assert!(r.dts_hd_header.is_some());
            assert!(r.duration_ns.is_some_and(|n| n > 0));
            assert_eq!(r.streams.len(), 1);
        }
    }
    // Stretches from the first bytes: a start in tenths of a second and a packet count.
    let at = |i: usize| i64::from(data.get(i).copied().unwrap_or(0));
    let intervals = [
        Interval {
            start_ns: Some(at(0) * 100_000_000 - 1_000_000_000),
            end: End::Packets(u64::from(data.get(1).copied().unwrap_or(1))),
        },
        Interval {
            start_ns: None,
            end: End::After(at(2) * 100_000_000),
        },
        Interval {
            start_ns: Some(at(3) * 100_000_000),
            end: End::At(at(4) * 100_000_000),
        },
    ];
    if let Ok(list) = packets(data, &Limits::default(), None, &intervals) {
        let json = serde_json::to_string(&list).expect("a list always serializes");
        let back: pieria_probe::PacketList = serde_json::from_str(&json).expect("it reads back");
        assert_eq!(back, list);
    }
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
