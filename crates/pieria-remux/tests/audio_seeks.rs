//! Skipping MP4 audio bytes must leave the same clock as reading them all.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::cell::Cell;
use std::io;
use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::{Error, Limits, Source};
use pieria_probe::Details;
use pieria_remux::{AudioCopy, File, rescale};

struct Reader<'a> {
    data: &'a [u8],
    bytes: Cell<usize>,
}

impl Source for Reader<'_> {
    fn size(&self) -> Option<u64> {
        self.data.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.data.read_at(offset, buf)?;
        self.bytes.set(self.bytes.get() + n);
        Ok(n)
    }
}

fn file(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

fn copy(data: &[u8], file: &File<'_>, mp4: bool) -> AudioCopy {
    let limits = Limits::default();
    let report = pieria_probe::probe(data, &limits).unwrap();
    let stream = report
        .streams
        .iter()
        .find(|s| matches!(s.details, Details::Audio(_)))
        .unwrap();
    AudioCopy::new(data, file, stream, mp4, &limits).unwrap()
}

#[test]
fn each_side_of_a_cut_keeps_the_correct_packets_without_the_earlier_payloads() {
    for (name, mp4) in [
        ("audio-aac.mp4", false),
        ("audio-aac.mp4", true),
        ("hevc-audio-first.mp4", true),
        ("audio-mp3-22k.mp4", false),
        (
            "../../../pieria-mp4/tests/files/h264-aac-fragmented.mp4",
            true,
        ),
    ] {
        let data = file(name);
        let limits = Limits::default();
        let movie = pieria_mp4::read(&data, &limits).unwrap();
        let file = File::Mp4(&movie);
        let copy = copy(&data, &file, mp4);
        let source = Reader {
            data: &data,
            bytes: Cell::new(0),
        };
        let mut full = Vec::new();
        copy.each(&source, &file, &limits, |packet| {
            full.push(packet);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        assert!(full.len() > 4);
        let all = source.bytes.get();
        let placed = |ticks| rescale(ticks, copy.clock().timescale, 1_000_000_000);
        let cut = placed(full[full.len() * 3 / 4].dts);
        for start in [cut - 1, cut, cut + 1, i64::MAX] {
            source.bytes.set(0);
            let mut kept = Vec::new();
            copy.each_near(&source, &file, &limits, Some(start), |packet| {
                kept.push(packet);
                Ok(ControlFlow::Continue(()))
            })
            .unwrap();
            let skipped: usize = full
                .iter()
                .filter(|p| placed(p.dts) < start)
                .map(|p| p.data.len())
                .sum();
            assert!(skipped > 0);
            assert_eq!(source.bytes.get(), all - skipped, "{name}");
            assert!(
                kept.iter()
                    .eq(full.iter().filter(|p| placed(p.dts) >= start)),
                "{name}"
            );
        }
    }
}

#[test]
fn skipping_cannot_bypass_overlap_size_or_offset_checks() {
    let limits = Limits::default();
    let rejected = |data: &[u8], movie: &pieria_mp4::Movie, budget: &Limits| {
        let file = File::Mp4(movie);
        copy(data, &file, false).each_near(data, &file, budget, Some(i64::MAX), |_| unreachable!())
    };
    let data = file("audio-overlapping.mp4");
    let movie = pieria_mp4::read(&data, &limits).unwrap();
    assert!(matches!(
        rejected(&data, &movie, &limits),
        Err(Error::Invalid { .. })
    ));
    let data = file("audio-aac.mp4");
    let mut movie = pieria_mp4::read(&data, &limits).unwrap();
    let small = Limits {
        max_allocation: 1,
        ..limits
    };
    assert!(matches!(
        rejected(&data, &movie, &small),
        Err(Error::TooLarge { .. })
    ));
    movie.tracks[0].sample_tables.chunk_offsets[0] = data.len() as u64;
    assert!(matches!(
        rejected(&data, &movie, &limits),
        Err(Error::Truncated { .. })
    ));
}
