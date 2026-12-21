//! One stream's packets within stretches of time, checked against what ffprobe's
//! `-show_packets -read_intervals` gave for the same committed files (`packets-ffprobe.txt`),
//! and a transport stream read from a seek point rather than whole.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;

use pieria_core::{Limits, Source};
use pieria_probe::{End, Interval, Packet, packets};

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// A packet as ffprobe prints it: times in microseconds, `None` for `N/A`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Printed {
    pts: Option<i64>,
    dts: Option<i64>,
    key: bool,
}

fn micros(text: &str) -> Option<i64> {
    let (whole, fraction) = text.split_once('.')?;
    let sign = if whole.starts_with('-') { -1 } else { 1 };
    let whole: i64 = whole.trim_start_matches('-').parse().unwrap();
    Some(sign * (whole * 1_000_000 + fraction.parse::<i64>().unwrap()))
}

/// ffprobe's packets for each file in `packets-ffprobe.txt`.
fn reference() -> BTreeMap<String, Vec<Printed>> {
    let text = std::fs::read_to_string(path("packets-ffprobe.txt")).unwrap();
    let mut out: BTreeMap<String, Vec<Printed>> = BTreeMap::new();
    let mut file = String::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split(',').collect();
        match fields[..] {
            [pts, dts, flags] => out.entry(file.clone()).or_default().push(Printed {
                pts: micros(pts),
                dts: micros(dts),
                key: flags.starts_with('K'),
            }),
            _ => file = line.to_owned(),
        }
    }
    out
}

/// The stretches `make.sh` asked ffprobe for: `%+#5,1.95%+#1,2.3%+#1,0%+#1,9%+#1,-5%+#1,`
/// `1.2%1.5,2.5%+0.3,5.4%`.
fn stretches() -> Vec<Interval> {
    let s = |seconds: f64| Some((seconds * 1e9).round() as i64);
    let at = |start_ns, end| Interval { start_ns, end };
    vec![
        at(None, End::Packets(5)),
        at(s(1.95), End::Packets(1)),
        at(s(2.3), End::Packets(1)),
        at(s(0.0), End::Packets(1)),
        at(s(9.0), End::Packets(1)),
        at(s(-5.0), End::Packets(1)),
        at(s(1.2), End::At(1_500_000_000)),
        at(s(2.5), End::After(300_000_000)),
        at(s(5.4), End::Open),
    ]
}

fn read(name: &str, intervals: &[Interval]) -> Vec<Packet> {
    let file = std::fs::File::open(path(name)).unwrap();
    packets(&file, &Limits::default(), Some(0), intervals)
        .unwrap()
        .packets
}

/// Whether a time in nanoseconds is what ffprobe printed, to its microsecond.
fn same(ns: Option<i64>, printed: Option<i64>) -> bool {
    match (ns, printed) {
        (Some(ns), Some(us)) => (ns as f64 / 1000.0 - us as f64).abs() <= 1.0,
        (ns, us) => ns == us,
    }
}

#[test]
fn lists_the_packets_ffprobe_lists_in_each_stretch() {
    let reference = reference();
    for name in [
        "packets.mkv",
        "packets-uncued.mkv",
        "packets.mp4",
        "packets.avi",
    ] {
        let got = read(name, &stretches());
        let want = &reference[name];
        assert_eq!(got.len(), want.len(), "{name}");
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            assert!(same(g.pts_ns, w.pts), "{name} {i}: {g:?} {w:?}");
            assert_eq!(g.keyframe, w.key, "{name} {i}");
            // ffprobe gives Matroska's first two packets after each seek no decode time.
            if w.dts.is_some() {
                assert!(same(g.dts_ns, w.dts), "{name} {i}: {g:?} {w:?}");
            } else {
                assert!(g.dts_ns.is_some(), "{name} {i}");
            }
        }
    }
}

#[test]
fn works_matroskas_decode_times_out_as_mp4_stores_them() {
    // The same frames in both files: Matroska's decode times, worked out, are within a
    // millisecond (its timestamps' step) of those MP4 stores, the first two after a seek too.
    let mkv = read("packets.mkv", &stretches());
    let mp4 = read("packets.mp4", &stretches());
    for (m, p) in mkv.iter().zip(&mp4) {
        let (m, p) = (m.dts_ns.unwrap(), p.dts_ns.unwrap());
        assert!((m - p).abs() <= 1_000_000, "{m} {p}");
    }
}

/// The packets ffprobe's whole list gives for a stretch starting at `start` µs and `count`
/// packets long: from the latest keyframe shown at or before the start, or the first keyframe.
fn expected(all: &[Printed], start: i64, count: usize) -> Vec<Printed> {
    let first = all
        .iter()
        .rposition(|p| p.key && p.pts.unwrap() <= start)
        .or_else(|| all.iter().position(|p| p.key))
        .unwrap();
    all[first..].iter().take(count).copied().collect()
}

#[test]
fn seeks_a_transport_stream_to_the_keyframe_before_each_start() {
    let all = &reference()["packets.ts"];
    // ffmpeg's transport streams start 1.4 s in.
    for start in [0.0, 1.4, 1.95, 2.3, 3.62, 4.4, 6.9, 9.0] {
        let start_us = (start * 1e6) as i64;
        let interval = Interval {
            start_ns: Some(start_us * 1000),
            end: End::Packets(3),
        };
        let got = read("packets.ts", &[interval]);
        let want = expected(all, start_us, 3);
        assert_eq!(got.len(), want.len(), "{start}");
        for (g, w) in got.iter().zip(&want) {
            assert!(
                same(g.pts_ns, w.pts) && same(g.dts_ns, w.dts),
                "{start}: {g:?} {w:?}"
            );
            assert_eq!(g.keyframe, w.key, "{start}");
        }
    }
}

/// A source that counts the bytes read from it.
struct Counted {
    data: Vec<u8>,
    read: Cell<u64>,
}

impl Source for Counted {
    fn size(&self) -> Option<u64> {
        self.data.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.data.read_at(offset, buf)?;
        self.read.set(self.read.get() + n as u64);
        Ok(n)
    }
}

/// Ten minutes of H.264 frames of a kilobyte each, 24 a second, a keyframe every twelfth, as
/// ffmpeg's muxer lays them out, written by Pieria's own transport stream writer.
fn long_stream() -> Vec<u8> {
    use pieria_ts::{Codec, Frame, StreamSetup, Writer};
    let record = vec![
        1, 0x64, 0, 0x0A, 0xFF, 0xE1, 0, 4, 0x67, 0x64, 0, 0x0A, 1, 0, 2, 0x68, 0xEB,
    ];
    let setup = StreamSetup {
        pid: 0x100,
        codec: Codec::H264 { record },
        language: None,
    };
    let mut w = Writer::new(&[setup]).unwrap();
    let mut out = Vec::new();
    w.start_chunk(&mut out);
    for n in 0..24 * 600 {
        let key = n % 12 == 0;
        let mut unit = vec![if key { 0x65 } else { 0x41 }, 0x88, 0x84];
        unit.resize(1024, 0x5A);
        let data = [(unit.len() as u32).to_be_bytes().to_vec(), unit].concat();
        let t = i64::from(n) * 3750;
        w.write_frame(
            &Frame {
                stream: 0,
                pts: t,
                dts: t,
                keyframe: key,
                data: &data,
            },
            &mut out,
        )
        .unwrap();
    }
    w.end_chunk(&mut out);
    out
}

#[test]
fn reads_a_stretch_of_a_transport_stream_without_reading_it_whole() {
    let source = Counted {
        data: long_stream(),
        read: Cell::new(0),
    };
    let size = source.data.len() as u64;
    // What describing the file takes, which a listing does too: the probe, then the transport
    // stream's tables and its first and last times again. Each reads the last 4 MiB.
    let start = pieria_probe::probe(&source, &Limits::default())
        .unwrap()
        .start_ns
        .unwrap();
    pieria_ts::read(&source, &Limits::default()).unwrap();
    let described = source.read.replace(0);
    // Five minutes and a quarter of a second in: the keyframe at five minutes.
    let interval = Interval {
        start_ns: Some(start + 300_250_000_000),
        end: End::Packets(2),
    };
    let list = packets(&source, &Limits::default(), None, &[interval]).unwrap();
    assert_eq!(list.packets.len(), 2);
    assert_eq!(list.packets[0].pts_ns, Some(start + 300_000_000_000));
    assert!(list.packets[0].keyframe && !list.packets[1].keyframe);
    // The seek and the stretch itself: under a megabyte of the 16.
    let stretch = source.read.get() - described;
    assert!(
        stretch < 1 << 20,
        "read {stretch} of {size} bytes past the description"
    );
}

/// `seconds` of H.264 frames of a kilobyte each, 24 a second, written by Pieria's own transport
/// stream writer, which marks the frames `key` picks as random access points. With `idr` those
/// frames are IDR slices, as the codec's headers tell; without, plain slices that only the mark
/// tells apart.
fn marked_stream(seconds: u32, key: impl Fn(u32) -> bool, idr: bool) -> Vec<u8> {
    use pieria_ts::{Codec, Frame, StreamSetup, Writer};
    let record = vec![
        1, 0x64, 0, 0x0A, 0xFF, 0xE1, 0, 4, 0x67, 0x64, 0, 0x0A, 1, 0, 2, 0x68, 0xEB,
    ];
    let setup = StreamSetup {
        pid: 0x100,
        codec: Codec::H264 { record },
        language: None,
    };
    let mut w = Writer::new(&[setup]).unwrap();
    let mut out = Vec::new();
    w.start_chunk(&mut out);
    for n in 0..24 * seconds {
        let keyframe = key(n);
        let mut unit = vec![if keyframe && idr { 0x65 } else { 0x41 }, 0x88, 0x84];
        unit.resize(1024, 0x5A);
        let data = [(unit.len() as u32).to_be_bytes().to_vec(), unit].concat();
        let t = i64::from(n) * 3750;
        w.write_frame(
            &Frame {
                stream: 0,
                pts: t,
                dts: t,
                keyframe,
                data: &data,
            },
            &mut out,
        )
        .unwrap();
    }
    w.end_chunk(&mut out);
    out
}

#[test]
fn takes_a_transport_streams_random_access_marks_as_keyframes() {
    // Keyframes every half second that the H.264 headers don't call keyframes, marked by the
    // muxer: a stretch 5.25 s in starts at the one at 5 s.
    let data = marked_stream(10, |n| n % 12 == 0, false);
    let start = pieria_probe::probe(&data, &Limits::default())
        .unwrap()
        .start_ns
        .unwrap();
    let interval = Interval {
        start_ns: Some(start + 5_250_000_000),
        end: End::Packets(2),
    };
    let list = packets(&data, &Limits::default(), None, &[interval]).unwrap();
    assert_eq!(list.packets.len(), 2);
    assert_eq!(list.packets[0].pts_ns, Some(start + 5_000_000_000));
    assert!(list.packets[0].keyframe && !list.packets[1].keyframe);
}

#[test]
fn looks_further_back_without_reading_a_transport_stream_to_its_end() {
    // Ten minutes with one keyframe, the first frame: each search further back for a keyframe
    // before 5 minutes in stops at the start, not at the file's end.
    let source = Counted {
        data: marked_stream(600, |n| n == 0, true),
        read: Cell::new(0),
    };
    let size = source.data.len() as u64;
    let start = pieria_probe::probe(&source, &Limits::default())
        .unwrap()
        .start_ns
        .unwrap();
    pieria_ts::read(&source, &Limits::default()).unwrap();
    let described = source.read.replace(0);
    let interval = Interval {
        start_ns: Some(start + 300_250_000_000),
        end: End::Packets(1),
    };
    let list = packets(&source, &Limits::default(), None, &[interval]).unwrap();
    assert_eq!(list.packets.len(), 1);
    assert_eq!(list.packets[0].pts_ns, Some(start));
    assert!(list.packets[0].keyframe);
    // The searches go back 1, 2, 4… s, together about twice the 5 minutes, and the last one
    // reads from the file's start to 5 minutes in: well under twice the file.
    let stretch = source.read.get() - described;
    assert!(
        stretch < 2 * size,
        "read {stretch} bytes past the description of a {size}-byte file"
    );
}
