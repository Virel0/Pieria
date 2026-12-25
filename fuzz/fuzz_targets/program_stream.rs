//! Reads any bytes as an MPEG program stream, alone and joined to themselves, then every
//! stream's packets, and describes them: nothing panics, each stream is listed once, starts no
//! later than its latest time and with its own packets, and a walk gives each listed stream's
//! packets in file order, inside the data and no larger than it. The report has the same
//! streams, numbered in order. A video stream cut into frames gives each in file order, its
//! keyframes are among them, and audio decodes without a panic, every block's speakers matching
//! its channels.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_audio::Audio;
use pieria_probe::{Container, Details, keyframes, probe};
use pieria_ts::ps::{ProgramStream, each_chunk, each_picture, each_picture_from, read};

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
            match s.details {
                Details::Video(_) => pictures(data, &ps, i, of.id, &limits),
                // One of the two an input, as each takes most of its time.
                Details::Audio(_) if data.len() % 2 == 0 => audio(data, i),
                Details::Audio(_) => audio_from(data, i),
                _ => {}
            }
        }
    }
}

/// The video stream numbered `id`, at `index` in the report, frame by frame.
fn pictures(data: &[u8], ps: &ProgramStream, index: usize, id: u16, limits: &Limits) {
    let (mut last, mut held) = (0, 0);
    let mut keys = Vec::new();
    let whole = each_picture(data, ps, id, limits, |p| {
        assert!(p.offset >= last && !p.data.is_empty());
        last = p.offset;
        held += p.data.len();
        if let (true, Some(_)) = (p.keyframe, p.pts) {
            keys.push(p.pts);
        }
        Ok(ControlFlow::Continue(()))
    });
    assert!(held <= data.len());
    let from = data.last().map_or(0, |&b| i64::from(b) * 9000);
    let _ = each_picture_from(data, ps, id, from, limits, |p| {
        assert!((p.offset as usize) < data.len());
        Ok(ControlFlow::Continue(()))
    });
    if let (Ok(()), Ok(list)) = (whole, keyframes(data, limits, Some(index))) {
        keys.sort_unstable();
        assert!(list.keyframes.len() <= keys.len());
        assert!(keys.is_empty() || !list.keyframes.is_empty());
    }
}

/// The audio stream at `index` in the report, decoded.
fn audio(data: &[u8], index: usize) {
    let limits = Limits {
        max_allocation: 1 << 22,
        ..Limits::default()
    };
    let mut counted = 0u64;
    let decoded = pieria_audio::each_block(data, Some(index), &limits, |audio, speakers| {
        let (channels, len) = match audio {
            Audio::Int(b) => (b.channels, b.len),
            Audio::Float(b) => (b.channels, b.len),
        };
        assert_eq!(speakers.len(), usize::from(channels));
        counted += len as u64;
        Ok(ControlFlow::Continue(()))
    });
    if let Ok(decoded) = decoded {
        assert_eq!(decoded.samples, counted);
    }
}

/// The audio stream at `index` in the report, decoded from a time the last byte gives.
fn audio_from(data: &[u8], index: usize) {
    let limits = Limits {
        max_allocation: 1 << 22,
        ..Limits::default()
    };
    let from = data.last().map_or(0, |&b| u64::from(b) * 100_000_000);
    let _ = pieria_audio::each_block_from(
        data,
        Some(index),
        &limits,
        from,
        |_| {},
        |_, _, _| Ok(ControlFlow::Continue(())),
    );
}
