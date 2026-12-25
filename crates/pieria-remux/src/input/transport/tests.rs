use pieria_ts::{Codec, Frame, StreamSetup, Writer};

use super::*;

/// A transport stream of `seconds` of H.264 at 25 fps, an IDR picture every second and `size`
/// bytes a picture, its first shown at `first` ticks.
fn stream_of(seconds: i64, size: usize, first: i64) -> Vec<u8> {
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
    for n in 0..seconds * 25 {
        let key = n % 25 == 0;
        let unit = [
            &[if key { 0x65 } else { 0x41 }, 0x88][..],
            &vec![0x55; size],
        ]
        .concat();
        let data = [&(unit.len() as u32).to_be_bytes()[..], &unit].concat();
        let frame = Frame {
            stream: 0,
            pts: first + n * 3600,
            dts: first + n * 3600,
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
