use super::*;
use crate::Role;

/// A copy of MP3 frames on a 90 kHz track, so times pass through unchanged, into segments
/// starting at `starts` (in ticks), from segment `first` on.
fn copy(starts: &[i64], first: usize) -> AudioTs {
    let setup = StreamSetup {
        pid: FIRST_PID,
        codec: pieria_ts::Codec::Mp3 {
            sample_rate: 48_000,
        },
        language: None,
    };
    AudioTs {
        writer: Writer::new(&[setup]).unwrap(),
        times: SampleTimes::new(CLOCK, None, None),
        timescale: CLOCK,
        durations: Durations::Stored,
        offset: 0,
        starts: starts.to_vec(),
        first,
        open: None,
        lasted: (0, 0),
        before: None,
        previous: None,
        out: Vec::new(),
        done: Vec::new(),
    }
}

fn frame(pts: i64, duration: u64) -> Packet {
    Packet {
        role: Role::Audio,
        pts,
        dts: pts,
        duration: Some(duration),
        keyframe: true,
        data: vec![0xFF; 100],
    }
}

/// Each segment's number, length and size in transport packets, as the copy gives them.
fn run(ts: &mut AudioTs, frames: &[(i64, u64)]) -> Vec<(usize, i64, usize)> {
    let mut out = Vec::new();
    for &(pts, duration) in frames {
        if let Some(s) = ts.push(&frame(pts, duration)).unwrap() {
            out.push((s.segment, s.length, s.bytes.len() / 188));
        }
    }
    if let Some(s) = ts.finish() {
        out.push((s.segment, s.length, s.bytes.len() / 188));
    }
    out
}

#[test]
fn cuts_at_the_first_frame_at_or_past_each_start() {
    // Frames every 2,160 ticks from before the first start; starts at 0, 5,000 and 6,000,
    // where no frame falls between 5,000 and 6,000; the last frame lasts 1,000 as stored.
    let frames = [
        (-2160, 2160),
        (0, 2160),
        (2160, 2160),
        (4320, 2160),
        (6480, 2160),
        (8640, 1000),
    ];
    let got = run(&mut copy(&[0, 5000, 6000], 0), &frames);
    // Segment 0 from the frame before 0 to the first at or past 5,000, which starts segment 2:
    // segment 1 holds nothing and isn't written. The last segment's length adds up its
    // frames' stored durations. Each segment: the two tables, and one PES packet of its
    // frames, in packets of 188 bytes.
    assert_eq!(got, [(0, 8640, 2 + 3), (2, 3160, 2 + 2)]);
}

#[test]
fn a_last_segment_of_one_frame_lasts_as_long_as_the_frame_before() {
    let got = run(
        &mut copy(&[0, 4000], 0),
        &[(0, 2160), (2160, 2160), (4320, 500)],
    );
    assert_eq!(got, [(0, 4320, 2 + 2), (1, 2160, 2 + 1)]);
}

#[test]
fn a_copy_from_a_later_segment_drops_the_frames_before_it() {
    let frames = [(0, 2160), (2160, 2160), (4320, 2160), (6480, 2160)];
    let got = run(&mut copy(&[0, 4000], 1), &frames);
    assert_eq!(got, [(1, 4320, 2 + 2)]);
    let mut from_start = copy(&[0, 4000], 0);
    let all = run(&mut from_start, &frames);
    assert_eq!(all, [(0, 4320, 2 + 2), (1, 4320, 2 + 2)]);
}

#[test]
fn every_segment_starts_with_the_tables_and_a_clock_reference() {
    let mut ts = copy(&[0, 4000], 0);
    let mut segments = Vec::new();
    for pts in [0, 2160, 4320, 6480] {
        if let Some(s) = ts.push(&frame(pts, 2160)).unwrap() {
            segments.push(s.bytes.to_vec());
        }
    }
    segments.push(ts.finish().unwrap().bytes.to_vec());
    for (n, s) in segments.iter().enumerate() {
        let pids: Vec<u16> = s
            .chunks(188)
            .map(|p| u16::from_be_bytes([p[1] & 0x1F, p[2]]))
            .collect();
        assert_eq!(&pids[..3], [0, 0x1000, FIRST_PID], "segment {n}");
        // The first PES packet's adaptation field: random access and a clock reference.
        assert_eq!(s[2 * 188 + 5], 0x50, "segment {n}");
    }
}
