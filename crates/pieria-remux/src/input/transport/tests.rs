use pieria_ts::{Codec, Frame, StreamSetup, Writer};

use super::*;

/// A transport stream of `seconds` of H.264 at 25 fps, an IDR picture every second and `size`
/// bytes a picture, its first shown at `first` ticks.
fn stream_of(seconds: i64, size: usize, first: i64) -> Vec<u8> {
    let times = (0..seconds * 25).map(|n| (first + n * 3600, first + n * 3600));
    stream_shown(times, size)
}

/// [`stream_of`] with the presentation and decoding time of each picture.
fn stream_shown(times: impl Iterator<Item = (i64, i64)>, size: usize) -> Vec<u8> {
    // A record of any parameter sets: nothing here decodes.
    let record = vec![
        1, 66, 0, 30, 0xFF, 0xE1, 0, 4, 0x67, 66, 0, 30, 1, 0, 2, 0x68, 0xCE,
    ];
    let setup = StreamSetup {
        pid: 0x100,
        codec: Codec::H264 { record },
        language: None,
    };
    let mut writer = Writer::new(&[setup]).unwrap();
    let mut out = Vec::new();
    writer.start_chunk(&mut out);
    for (n, (pts, dts)) in times.enumerate() {
        let key = n % 25 == 0;
        let unit = [
            &[if key { 0x65 } else { 0x41 }, 0x88][..],
            &vec![0x55; size],
        ]
        .concat();
        let data = [&(unit.len() as u32).to_be_bytes()[..], &unit].concat();
        let frame = Frame {
            stream: 0,
            pts,
            dts,
            keyframe: key,
            data: &data,
        };
        writer.write_frame(&frame, &mut out).unwrap();
    }
    writer.end_chunk(&mut out);
    out
}

/// Every video frame's time and whether it's a keyframe, from `start` on.
fn frames(file: &[u8], start: Option<Start>) -> Vec<(i64, bool)> {
    let limits = Limits::default();
    let ts = pieria_ts::read(&file.to_vec(), &limits).unwrap();
    let wanted = Wanted {
        video: Some(0x100),
        audio: None,
        reorder_frames: 0,
        frame_rate: (25, 1),
    };
    let mut out = Vec::new();
    each(&file.to_vec(), &ts, wanted, start, &limits, &mut |p| {
        out.push((p.pts, p.keyframe));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn finds_the_last_keyframe_at_or_before_a_time() {
    // 60 s in 9 MB, more than the stretch read back at first; 126,000 more on MPEG-TS's clock.
    let file = stream_of(60, 6000, 9_000);
    assert!(file.len() as u64 > 2 * STRETCH);
    let limits = Limits::default();
    let ts = pieria_ts::read(&file, &limits).unwrap();
    let all = frames(&file, None);
    assert_eq!(all.len(), 1500);
    for at in [0, 1, 24, 25, 26, 700, 1111, 1474, 1475, 1499] {
        let time = all[at].0;
        let start = transport_start(&file, &ts, 0x100, time, &limits).unwrap();
        let key = at / 25 * 25;
        assert_eq!(start.unwrap().keyframe_pts, all[key].0, "at frame {at}");
        assert_eq!(frames(&file, start), all[key..], "from frame {at}");
    }
    // Between frames, past the end, and before the first.
    let start = |t| transport_start(&file, &ts, 0x100, t, &limits).unwrap();
    assert_eq!(start(all[25].0 - 1).unwrap().keyframe_pts, all[0].0);
    assert_eq!(start(i64::MAX / 2).unwrap().keyframe_pts, all[1475].0);
    assert_eq!(start(all[0].0 - 1), None);
}

#[test]
fn a_keyframe_further_back_than_the_first_stretch_is_found() {
    // Pictures so large that a second holds more than the first stretch.
    let file = stream_of(3, 400_000, 0);
    let limits = Limits::default();
    let ts = pieria_ts::read(&file, &limits).unwrap();
    let all = frames(&file, None);
    let start = transport_start(&file, &ts, 0x100, all[74].0, &limits).unwrap();
    assert_eq!(start.unwrap().keyframe_pts, all[50].0);
}

#[test]
fn times_count_on_across_the_clocks_wrap() {
    // The clock wraps a second in.
    let file = stream_of(4, 100, (1 << 33) - 90_000 - 126_000);
    let all = frames(&file, None);
    assert!(all.windows(2).all(|w| w[1].0 - w[0].0 == 3600), "{all:?}");
    assert_eq!(all[25].0, 1 << 33);
}

#[test]
fn audio_and_other_streams_are_refused() {
    let file = stream_of(1, 100, 0);
    let limits = Limits::default();
    let ts = pieria_ts::read(&file, &limits).unwrap();
    for (video, audio) in [(Some(0x100), Some(0x101)), (Some(0x222), None)] {
        let wanted = Wanted {
            video,
            audio,
            reorder_frames: 0,
            frame_rate: (25, 1),
        };
        let mut none = |_| Ok(ControlFlow::Continue(()));
        let refused = each(&file, &ts, wanted, None, &limits, &mut none);
        assert!(
            matches!(refused, Err(Error::Unsupported { .. })),
            "{refused:?}"
        );
    }
}

#[test]
fn a_keyframe_without_its_sequences_headers_isnt_started_at() {
    let mut file = stream_of(4, 100, 9_000);
    // The parameter sets the writer puts at each keyframe, all but the first's made filler.
    let sets: Vec<usize> = (0..file.len() - 4)
        .filter(|&at| file[at..].starts_with(&[0x67, 66, 0, 30]))
        .collect();
    assert_eq!(sets.len(), 4);
    for at in &sets[1..] {
        file[*at] = 0x6C;
    }
    let limits = Limits::default();
    let ts = pieria_ts::read(&file, &limits).unwrap();
    let all = frames(&file, None);
    let start = transport_start(&file, &ts, 0x100, all[60].0, &limits).unwrap();
    assert_eq!(start.unwrap().keyframe_pts, all[0].0);
}

#[test]
fn a_clock_that_jumps_back_is_refused_where_its_seen() {
    let limits = Limits::default();
    let refused = |r: Result<(), Error>| {
        assert!(
            matches!(r, Err(Error::Unsupported { what, .. }) if what == JUMPS_BACK),
            "{r:?}"
        );
    };
    // A minute from ten minutes in, then 20 s from the start; and a minute, then two from the
    // start again, which end past where the first did.
    let hour = 90_000 * 3600;
    for joined in [
        [stream_of(60, 100, hour), stream_of(20, 100, 0)].concat(),
        [stream_of(60, 6000, 0), stream_of(120, 6000, 0)].concat(),
    ] {
        let ts = pieria_ts::read(&joined, &limits).unwrap();
        refused(transport_rises(&joined, &ts, 0x100));
    }
    // One that rises, across the clock's wrap too.
    for first in [0, (1 << 33) - 90_000 - 126_000] {
        let one = stream_of(60, 6000, first);
        let ts = pieria_ts::read(&one, &limits).unwrap();
        transport_rises(&one, &ts, 0x100).unwrap();
    }
    // A second back, too little for the places: seen in what a later run reads.
    let near = [stream_of(4, 100, 90_000), stream_of(20, 100, 3 * 90_000)].concat();
    let ts = pieria_ts::read(&near, &limits).unwrap();
    transport_rises(&near, &ts, 0x100).unwrap();
    let time = 126_000 + 10 * 90_000;
    refused(transport_start(&near, &ts, 0x100, time, &limits).map(drop));
}

/// Drops the decoding times of `file`'s PES packets, their flag cleared and their bytes made
/// stuffing.
fn without_decoding_times(file: &mut [u8]) -> usize {
    let mut dropped = 0;
    for at in 0..file.len() - 19 {
        if file[at..].starts_with(&[0, 0, 1, 0xE0]) && file[at + 7] & 0xC0 == 0xC0 {
            file[at + 7] &= !0x40;
            file[at + 9] = file[at + 9] & 0x0F | 0x20;
            file[at + 14..at + 19].fill(0xFF);
            dropped += 1;
        }
    }
    dropped
}

#[test]
fn frames_shown_out_of_order_without_decoding_times_are_no_jump() {
    // Every fourth picture stored first and three B-pictures after it; the first of each second
    // is a keyframe shown in order.
    let shown = |n: i64| match (n % 25, n % 25 % 4) {
        (0, _) => n,
        (_, 1) => (n + 3).min(n / 25 * 25 + 24),
        _ => n - 1,
    };
    let times = |n: i64| (90_000 + shown(n) * 3600, 90_000 + (n - 3) * 3600);
    let mut file = stream_shown((0..500).map(times), 100);
    assert!(without_decoding_times(&mut file) > 400);
    let limits = Limits::default();
    let ts = pieria_ts::read(&file, &limits).unwrap();
    let all = frames(&file, None);
    assert!(all.windows(2).any(|w| w[1].0 < w[0].0), "in order");
    for second in [1, 7, 19] {
        let key = all[second * 25];
        assert!(key.1);
        let start = transport_start(&file, &ts, 0x100, key.0 + 3600, &limits).unwrap();
        assert_eq!(start.unwrap().keyframe_pts, key.0, "second {second}");
    }
    // A clock that jumps back further than frames are reordered still is one.
    let mut joined = [stream_of(8, 100, 0), stream_of(20, 100, 3 * 90_000)].concat();
    without_decoding_times(&mut joined);
    let ts = pieria_ts::read(&joined, &limits).unwrap();
    let start = transport_start(&joined, &ts, 0x100, 126_000 + 15 * 90_000, &limits);
    assert!(matches!(start, Err(Error::Unsupported { what, .. }) if what == JUMPS_BACK));
}

#[test]
fn a_clock_that_starts_again_at_the_very_end_shows_in_the_files_last_time() {
    // Long enough that the last place looked at is before the restart, and the end of the file its
    // last time is read from after it.
    let joined = [stream_of(1200, 3000, 0), stream_of(60, 3000, 0)].concat();
    let limits = Limits::default();
    let ts = pieria_ts::read(&joined, &limits).unwrap();
    let refused = transport_rises(&joined, &ts, 0x100);
    assert!(matches!(refused, Err(Error::Unsupported { what, .. }) if what == JUMPS_BACK));
}

#[test]
fn times_that_halving_shows_out_of_order_are_refused() {
    let limits = Limits::default();
    let second = 90_000;
    // Falling where the later half is looked at, and rising where the sooner is.
    for (joined, time) in [
        ([stream_of(100, 6000, 0), stream_of(30, 6000, 0)], 200),
        (
            [
                stream_of(53, 6000, 1000 * second),
                stream_of(80, 6000, 500 * second),
            ],
            100,
        ),
    ] {
        let joined = joined.concat();
        let ts = pieria_ts::read(&joined, &limits).unwrap();
        let start = transport_start(&joined, &ts, 0x100, time * second, &limits);
        assert!(
            matches!(start, Err(Error::Unsupported { what, .. }) if what == JUMPS_BACK),
            "{start:?}"
        );
    }
}

#[test]
fn times_fall_only_a_little_and_only_where_no_frame_is_given_a_decoding_time() {
    let second = i64::from(CLOCK);
    let rises = |frames: &[(i64, Option<i64>)]| {
        let mut rises = Rises::default();
        let mut frames = frames.iter();
        frames.all(|&(pts, dts)| rises.next(pts, dts))
    };
    assert!(rises(&[(10 * second, None), (8 * second, None)]));
    assert!(!rises(&[(10 * second, None), (8 * second - 1, None)]));
    // Those before the first decoding time are left out.
    let given = (11 * second, Some(9 * second));
    assert!(rises(&[(10 * second, None), given, (9 * second, None)]));
    assert!(!rises(&[given, (9 * second - 1, None)]));
}
