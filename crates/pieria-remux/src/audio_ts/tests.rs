use super::*;
use crate::Role;
use durations::Given;

/// A copy of MP3 frames on a 90 kHz track, so times pass through unchanged, into segments
/// starting at `starts` (in ticks), from segment `first` on; `frame` is the codec's frame in
/// ticks, where it's known.
fn copy(starts: &[i64], first: usize, frame: Option<i64>) -> AudioTs {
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
        durations: Durations {
            frame,
            given: Given::Stored,
            first_stored: None,
            alike: false,
        },
        rate: None,
        // The stream's first frame taken as seen, so a segment's first frame counts as `frame`.
        first_seen: true,
        offset: 0,
        starts: starts.to_vec(),
        first,
        open: None,
        lasted: 0,
        out: Vec::new(),
        done: Vec::new(),
        handed: false,
    }
}

fn frame(pts: i64, duration: u64, size: usize) -> Packet {
    Packet {
        role: Role::Audio,
        pts,
        dts: pts,
        duration: Some(duration),
        keyframe: true,
        data: vec![0xFF; size],
    }
}

/// Each segment's number, length and size in transport packets, put together from the bytes
/// handed on.
fn run(ts: &mut AudioTs, frames: &[(i64, u64)]) -> Result<Vec<(usize, i64, usize)>, Error> {
    let mut out = Vec::new();
    let mut bytes = 0;
    for &(pts, duration) in frames {
        let step = ts.push(&frame(pts, duration, 100))?;
        if let Some(e) = step.ended {
            out.push((e.segment, e.length, (bytes + e.bytes.len()) / 188));
            bytes = 0;
        }
        bytes += step.bytes.map_or(0, |(_, b)| b.len());
    }
    let e = ts.finish()?;
    out.push((e.segment, e.length, (bytes + e.bytes.len()) / 188));
    Ok(out)
}

#[test]
fn cuts_at_the_first_frame_at_or_past_each_start() {
    // Frames every 2,160 ticks from before the first start; starts at 0 and 5,000; the last
    // frame lasts 1,000 as stored.
    let frames = [
        (-2160, 2160),
        (0, 2160),
        (2160, 2160),
        (4320, 2160),
        (6480, 2160),
        (8640, 1000),
    ];
    let got = run(&mut copy(&[0, 5000], 0, None), &frames).unwrap();
    // Segment 0 from the frame before 0 to the first at or past 5,000. The last segment's
    // length adds up its frames' stored durations. Each segment: the two tables, and one PES
    // packet of its frames, in packets of 188 bytes.
    assert_eq!(got, [(0, 8640, 2 + 3), (1, 3160, 2 + 2)]);
}

#[test]
fn a_last_segment_counts_its_first_frame_as_the_codecs_frame() {
    // The codec's frame is 2,000 ticks: the last segment's first frame counts that, the
    // others their stored durations.
    let frames = [(0, 2160), (2160, 2160), (4320, 2160), (6480, 500)];
    let got = run(&mut copy(&[0, 4000], 0, Some(2000)), &frames).unwrap();
    assert_eq!(got, [(0, 4320, 2 + 2), (1, 2500, 2 + 2)]);
    let got = run(&mut copy(&[0, 6000], 0, Some(2000)), &frames).unwrap();
    assert_eq!(got[1].1, 2000, "one frame");
}

#[test]
fn a_copy_from_a_later_segment_drops_the_frames_before_it() {
    let frames = [(0, 2160), (2160, 2160), (4320, 2160), (6480, 2160)];
    let got = run(&mut copy(&[0, 4000], 1, None), &frames).unwrap();
    assert_eq!(got, [(1, 4320, 2 + 2)]);
    let all = run(&mut copy(&[0, 4000], 0, None), &frames).unwrap();
    assert_eq!(all, [(0, 4320, 2 + 2), (1, 4320, 2 + 2)]);
}

#[test]
fn refuses_starts_that_would_leave_a_segment_empty() {
    let frames = [(0, 2160), (2160, 2160), (4320, 2160), (6480, 2160)];
    for (starts, first) in [
        // No frame between 5,000 and 6,000.
        (&[0, 5000, 6000][..], 0),
        // None after 9,000, from the start or from there.
        (&[0, 4000, 9000], 0),
        (&[0, 4000, 9000], 2),
        // The first frame is already past the second start.
        (&[-5000, -1000], 0),
    ] {
        let got = run(&mut copy(starts, first, None), &frames);
        assert!(got.is_err(), "{starts:?} from {first}");
    }
}

#[test]
fn every_segment_starts_with_the_tables_and_a_clock_reference() {
    let mut ts = copy(&[0, 4000], 0, None);
    let mut segments = Vec::new();
    for pts in [0, 2160, 4320, 6480] {
        if let Some(e) = ts.push(&frame(pts, 2160, 100)).unwrap().ended {
            segments.push(e.bytes.to_vec());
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

#[test]
fn holds_little_however_long_a_segment_runs() {
    // Frames in one segment, a second apart, of 2 KiB and of nothing, each of which becomes a
    // PES packet of its own: the bytes are handed on as they gather.
    let mut ts = copy(&[0], 0, None);
    let (mut handed, mut most) = (0usize, 0usize);
    for i in 0..20_000 {
        let size = if i % 2 == 0 { 2048 } else { 0 };
        let step = ts.push(&frame(i * 90_000, 90_000, size)).unwrap();
        handed += step.bytes.map_or(0, |(_, b)| b.len());
        most = most.max(ts.held());
    }
    assert!(handed > 20 * HAND_ON, "{handed}");
    assert!(most <= HELD_AT_MOST, "{most}");
}

#[test]
fn holds_at_most_one_hand_on_and_the_largest_pes_packet() {
    // Frames of 64 KiB, the largest a PES packet takes, in one segment and then each starting
    // a segment of its own.
    for every in [1, 0] {
        let starts: Vec<i64> = (0..40).map(|i| i * 90_000 * every).collect();
        let mut ts = copy(if every == 0 { &[0] } else { &starts }, 0, None);
        assert!(most_held(&mut ts) <= HELD_AT_MOST);
    }
}

/// The most bytes `ts` held while 40 frames of the largest size went through it.
fn most_held(ts: &mut AudioTs) -> usize {
    let mut most = 0usize;
    for i in 0..40 {
        ts.push(&frame(i * 90_000, 90_000, packets_max())).unwrap();
        most = most.max(ts.held());
    }
    most
}

/// The largest frame an MP3 PES packet holds.
fn packets_max() -> usize {
    0xFFFF - 8
}

#[test]
fn counts_the_samples_of_every_syncframe_in_an_e_ac_3_sample() {
    // A syncframe of `blocks` blocks (numblkscod), `words` 16-bit words long, of stream type
    // `stream_type`.
    let syncframe = |stream_type: u8, blocks: u8, words: usize| {
        let code = match blocks {
            1 => 0,
            2 => 1,
            3 => 2,
            _ => 3,
        };
        let size = words - 1;
        let mut f = vec![0; words * 2];
        f[..5].copy_from_slice(&[
            0x0B,
            0x77,
            (stream_type << 6) | u8::try_from(size >> 8).unwrap(),
            u8::try_from(size & 0xFF).unwrap(),
            code << 4,
        ]);
        f
    };
    assert_eq!(durations::eac3_samples(&syncframe(0, 6, 100)), Some(1536));
    let six_of_one: Vec<u8> = (0..6).flat_map(|_| syncframe(0, 1, 20)).collect();
    assert_eq!(durations::eac3_samples(&six_of_one), Some(1536));
    // A dependent substream's syncframe covers the same samples as its independent one's.
    let with_dependent = [syncframe(0, 3, 30), syncframe(1, 3, 30)].concat();
    assert_eq!(durations::eac3_samples(&with_dependent), Some(768));
    assert_eq!(durations::eac3_samples(&[0x0B, 0x77]), None);
}

#[test]
fn reads_an_mpeg_audio_frames_samples_from_its_header() {
    // Version and layer bits after the sync word: MPEG-1 layer I, II and III; MPEG-2 and 2.5
    // layer III; MPEG-2 layer II.
    assert_eq!(durations::mpeg_samples(&[0xFF, 0xFF]), Some(384));
    assert_eq!(durations::mpeg_samples(&[0xFF, 0xFD]), Some(1152));
    assert_eq!(durations::mpeg_samples(&[0xFF, 0xFB]), Some(1152));
    assert_eq!(durations::mpeg_samples(&[0xFF, 0xF3]), Some(576));
    assert_eq!(durations::mpeg_samples(&[0xFF, 0xE3]), Some(576));
    assert_eq!(durations::mpeg_samples(&[0xFF, 0xF5]), Some(1152));
    assert_eq!(durations::mpeg_samples(&[0xFF, 0xF1]), None);
    assert_eq!(durations::mpeg_samples(&[0x0B, 0x77]), None);
}
