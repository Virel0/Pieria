use super::*;

/// The time `ticks` as a PES header holds it, after the four bits `mark`.
fn field(mark: u8, ticks: u64) -> [u8; 5] {
    [
        mark << 4 | (ticks >> 30 << 1) as u8 | 1,
        (ticks >> 22) as u8,
        (ticks >> 15 << 1) as u8 | 1,
        (ticks >> 7) as u8,
        (ticks << 1) as u8 | 1,
    ]
}

/// A program stream of `seconds` of MPEG-2 pictures of 300 bytes at 25 a second from `first`
/// ticks on, a keyframe with a sequence header every second, a pack each.
fn stream(seconds: u64, first: u64) -> Vec<u8> {
    let mut out = Vec::new();
    for n in 0..seconds * 25 {
        let time = first + n * 3600;
        let clock = 1 << 46
            | (time >> 30) << 43
            | 1 << 42
            | (time >> 15 & 0x7FFF) << 27
            | 1 << 26
            | (time & 0x7FFF) << 11
            | 1 << 10
            | 1;
        out.extend_from_slice(&[0, 0, 1, 0xBA]);
        out.extend_from_slice(&u64::to_be_bytes(clock)[2..]);
        out.extend_from_slice(&[1, 0x89, 0xC3, 0xF8]);
        let mut data = vec![0x80, 0x80, 5];
        data.extend_from_slice(&field(2, time + 9000));
        let key = n % 25 == 0;
        if key {
            // 64x48 at 25 a second, and the extension that makes it MPEG-2.
            data.extend_from_slice(&[0, 0, 1, 0xB3, 4, 0, 0x30, 0x13, 0xFF, 0xFF, 0xE0, 0x18]);
            data.extend_from_slice(&[0, 0, 1, 0xB5, 0x14, 0x82, 0, 1, 0, 0]);
        }
        let place = (n % 25) as u8;
        let kind = if key { 1 } else { 2 };
        data.extend_from_slice(&[
            0,
            0,
            1,
            0,
            place >> 2,
            (place & 3) << 6 | kind << 3,
            0xFF,
            0xF8,
        ]);
        data.extend_from_slice(&[0, 0, 1, 0xB5, 0x8F, 0xFF, 0xFF, 0x80, 0x80, 0, 0, 1, 1]);
        data.extend_from_slice(&[0x55; 300]);
        out.extend_from_slice(&[0, 0, 1, 0xE0]);
        out.extend_from_slice(&(data.len() as u16).to_be_bytes());
        out.extend_from_slice(&data);
    }
    out
}

fn wanted(video: Option<u64>, audio: Option<u64>) -> Wanted {
    Wanted {
        video,
        audio,
        reorder_frames: 0,
        frame_rate: (25, 1),
    }
}

/// Every video frame's time, from `start` on.
fn frames(file: &[u8], start: Option<Start>) -> Vec<i64> {
    let limits = Limits::default();
    let ps = pieria_ts::ps::read(file, &limits).unwrap();
    let mut out = Vec::new();
    each(
        file,
        &ps,
        wanted(Some(0x1E0), None),
        start,
        &limits,
        &mut |p| {
            assert_eq!(p.keyframe, out.len() % 25 == 0);
            out.push(p.pts);
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    out
}

#[test]
fn a_later_start_gives_the_frames_from_its_keyframe_on() {
    // Across the clock's wrap, half a minute in.
    let file = stream(60, (1 << 33) - 30 * 90_000);
    let limits = Limits::default();
    let ps = pieria_ts::ps::read(&file[..], &limits).unwrap();
    let all = frames(&file, None);
    assert_eq!(all.len(), 1500);
    assert_eq!(program_time(&ps, 0x1E0), Some(all[0]));
    assert_eq!(program_time(&ps, 0x1E1), None);
    assert!(all.windows(2).all(|w| w[1] - w[0] == 3600));
    for n in [0, 24, 25, 700, 1111, 1499] {
        let start = program_start(&file[..], &ps, 0x1E0, all[n], &limits).unwrap();
        assert_eq!(start.unwrap().keyframe_pts, all[n / 25 * 25], "frame {n}");
        assert_eq!(frames(&file, start), all[n / 25 * 25..], "frame {n}");
    }
    let before = program_start(&file[..], &ps, 0x1E0, all[0] - 1, &limits);
    assert_eq!(before, Ok(None));
}

#[test]
fn a_clock_that_starts_again_is_refused() {
    let limits = Limits::default();
    let joined = [stream(20, 90_000), stream(20, 90_000)].concat();
    let ps = pieria_ts::ps::read(&joined[..], &limits).unwrap();
    let refused = program_rises(&ps);
    assert!(
        matches!(refused, Err(Error::Unsupported { what, .. }) if what == JUMPS_BACK),
        "{refused:?}"
    );
    let one = stream(40, (1 << 33) - 90_000);
    let ps = pieria_ts::ps::read(&one[..], &limits).unwrap();
    assert_eq!(program_rises(&ps), Ok(()));
}

#[test]
fn audio_and_other_streams_are_refused() {
    let file = stream(1, 0);
    let limits = Limits::default();
    let ps = pieria_ts::ps::read(&file[..], &limits).unwrap();
    for tracks in [
        wanted(Some(0x1E0), Some(0x80)),
        wanted(None, None),
        wanted(Some(0x1E5), None),
    ] {
        let mut none = |_| Ok(ControlFlow::Continue(()));
        let refused = each(&file[..], &ps, tracks, None, &limits, &mut none);
        assert!(
            matches!(refused, Err(Error::Unsupported { .. })),
            "{refused:?}"
        );
    }
}
