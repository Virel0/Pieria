//! Reads any bytes as a subtitle file, as a Matroska subtitle track's CodecPrivate and blocks,
//! and as a `tx3g` track's sample description and samples, then writes each as WebVTT and ASS:
//! nothing panics, the writers' output starts as its format does, and every event they write is
//! one line of ASS. Some blocks come without a BlockDuration, and the track with or without a
//! DefaultDuration, and the segment with or without an end: each lasts its own, else the
//! default, else until the next block that starts later or the segment's end, never below
//! zero and never past the end of time.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_subs::{
    Block, Sample, Subtitles, durations, from_matroska, from_tx3g, read_file, to_ass, to_webvtt,
};

const CODECS: [&str; 6] = [
    "S_TEXT/UTF8",
    "S_TEXT/ASS",
    "S_TEXT/SSA",
    "S_TEXT/WEBVTT",
    "D_WEBVTT/SUBTITLES",
    "S_VOBSUB",
];

fn write(subtitles: &Subtitles) {
    assert!(to_webvtt(subtitles).starts_with("WEBVTT\n"));
    let ass = to_ass(subtitles);
    let dialogue = ass.lines().filter(|l| l.starts_with("Dialogue: ")).count();
    assert!(dialogue >= subtitles.events.len());
}

/// `data` cut into pieces at each 0xFF byte, each piece's first byte giving its start.
fn pieces(data: &[u8]) -> impl Iterator<Item = (i64, &[u8])> {
    data.split(|&b| b == 0xFF).map(|piece| {
        let start = piece.first().map_or(0, |&b| i64::from(b) * 100_000_000);
        (start, piece.get(1..).unwrap_or_default())
    })
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    if let Ok(subtitles) = read_file(data, &limits) {
        write(&subtitles);
    }
    let Some((&choice, rest)) = data.split_first() else {
        return;
    };
    // The first piece is the CodecPrivate or the sample description; the rest are blocks or
    // samples.
    let mut parts = pieces(rest);
    let head = parts.next().map(|(_, p)| p).unwrap_or_default();
    let parts: Vec<(i64, &[u8])> = parts.collect();
    let codec = CODECS[usize::from(choice) % CODECS.len()];
    // A block whose first byte is odd has a BlockDuration, which may be below zero.
    let times: Vec<(i64, Option<i64>)> = parts
        .iter()
        .map(|&(start, p)| {
            let given = p.first().filter(|&&b| b & 1 == 1);
            (start, given.map(|&b| (i64::from(b) - 128) * 10_000_000))
        })
        .collect();
    let default = (choice & 2 == 2).then_some(i64::from(choice) * 10_000_000);
    let end = (choice & 4 == 4).then_some(i64::from(choice) * 50_000_000);
    let lasting = durations(&times, default, end);
    assert_eq!(lasting.len(), times.len());
    for (&(start, given), &d) in times.iter().zip(&lasting) {
        assert!(d >= 0);
        match given.or(default) {
            Some(g) => assert_eq!(d, g.max(0)),
            None => assert!(start.checked_add(d).is_some()),
        }
    }
    let blocks = parts.iter().zip(&lasting).map(|(&(start_ns, data), &duration_ns)| Block {
        start_ns,
        duration_ns,
        data,
    });
    if let Ok(subtitles) = from_matroska(codec, head, blocks, &limits) {
        write(&subtitles);
    }
    let samples = parts.iter().map(|&(start_ns, data)| Sample {
        start_ns,
        duration_ns: 1_000_000_000,
        data,
    });
    if let Ok(subtitles) = from_tx3g(head, samples, &limits) {
        write(&subtitles);
    }
    let names: Vec<String> = parts.iter().map(|(_, p)| String::from_utf8_lossy(p).into_owned()).collect();
    let fonts = pieria_subs::fonts::fonts(
        names.iter().enumerate().map(|(i, n)| (i, n.as_str(), n.as_str(), 0)),
    );
    assert!(fonts.iter().all(|f| pieria_subs::fonts::FONT_TYPES.contains(&f.mime_type)));
});
