//! Any bytes as a downloaded file, checked as `pieria check-source` does, whole and with limits
//! the first bytes give. Nothing panics; no more bytes are read than allowed; each finding that
//! isn't told has one reason and none that is has any; and the report's JSON reads back the same.
//! The Matroska reader's two ways into the middle of a file are tried at each cue and at places
//! the last bytes give: a cluster found lies past where it was looked for, and is found there again.

#![no_main]

use std::time::Duration;

use libfuzzer_sys::fuzz_target;
use pieria_check::{Finds, Options, Report, check};
use pieria_core::Limits;

fn holds(report: &Report) {
    assert!(report.bytes_read <= report.max_bytes);
    let reasons = |finding, streams: &[usize]| {
        let mut count = 0;
        for n in &report.not_told {
            count += usize::from(n.finding == finding && n.streams == streams);
        }
        count
    };
    let told = |finding, streams: &[usize], is: bool| {
        assert_eq!(reasons(finding, streams), usize::from(!is), "{finding:?}");
    };
    told(Finds::File, &[], report.file.is_some());
    for a in &report.audio {
        told(Finds::Silent, &[a.stream], a.silent.is_some());
        told(Finds::Damaged, &[a.stream], a.damaged.is_some());
        told(Finds::CutOff, &[a.stream], a.cut_off.is_some());
    }
    for p in &report.alike {
        told(Finds::Same, &p.streams, p.same.is_some());
        assert!(p.likeness.is_none_or(f32::is_finite));
    }
    for s in &report.subtitles {
        told(Finds::AfterStart, &[s.stream], s.after_start.is_some());
        told(Finds::Dialogue, &[s.stream], s.dialogue.is_some());
    }
    let json = serde_json::to_string(report).expect("a report always serializes");
    let back: serde_json::Value = serde_json::from_str(&json).expect("it reads back");
    assert_eq!(back["schema"], report.schema);
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 22,
        max_elements: 1 << 14,
        ..Limits::default()
    };
    let at = |i: usize| u64::from(data.get(i).copied().unwrap_or(0));
    let last = |i: usize| at(data.len().saturating_sub(i));
    for max_bytes in [1 << 24, last(1) * 1999] {
        let options = Options {
            max_bytes,
            max_time: Duration::from_secs(5),
        };
        if let Ok(report) = check(data, &options, &limits) {
            holds(&report);
        }
    }
    let Ok(mkv) = pieria_mkv::read(data, &limits) else {
        return;
    };
    let cues = pieria_mkv::read_cues(data, &mkv, &limits).unwrap_or_default();
    for cue in cues.iter().take(16) {
        let _ = pieria_mkv::cued_frame(data, &mkv, cue, &limits);
    }
    for i in 1..4 {
        let (from, within) = (last(i) * data.len() as u64 / 256, last(i + 1) * 256);
        if let Ok(Some((found, _))) = pieria_mkv::cluster_after(data, &mkv, from, within, &limits) {
            assert!(found >= from);
            let again = pieria_mkv::cluster_after(data, &mkv, found, 1, &limits);
            assert!(matches!(again, Ok(Some((at, _))) if at == found));
        }
    }
});
