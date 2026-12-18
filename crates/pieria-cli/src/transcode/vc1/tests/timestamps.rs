//! What a track's timestamps are, and which keyframe a later run starts at.

use std::ops::ControlFlow;

use pieria_core::Limits;

use super::super::*;
use super::stream::{Kind, config, frame, groups, shown, timestamps};
use crate::transcode::video::Cuts;

/// Watches `kinds` with `stamps` from the start: what the watch said first, and after how many
/// frames.
fn verdict(kinds: &[Kind], stamps: &[i64]) -> Option<(bool, usize)> {
    let mut watch = Watch::new(&config(), &Limits::default()).unwrap();
    for (n, (kind, &stamp)) in kinds.iter().zip(stamps).enumerate() {
        let unit = frame(*kind);
        if let Some(delayed) = watch.frame(&[&unit], stamp).unwrap() {
            return Some((delayed, n + 1));
        }
    }
    None
}

#[test]
fn an_anchor_and_its_b_pictures_say_what_the_timestamps_are() {
    let (kinds, _) = groups(2);
    // Decoding times: said once the first anchor with B pictures behind it is put out, when
    // the next anchor has come and the frame after it starts.
    assert_eq!(verdict(&kinds, &timestamps(&kinds, true)), Some((true, 6)));
    assert_eq!(
        verdict(&kinds, &timestamps(&kinds, false)),
        Some((false, 6))
    );
    // Without B pictures nothing says.
    let anchors = [Kind::I, Kind::P, Kind::P, Kind::P, Kind::I, Kind::P];
    assert_eq!(verdict(&anchors, &timestamps(&anchors, true)), None);
}

#[test]
fn a_stray_step_back_doesnt_make_decoding_times_presentation_times() {
    let (kinds, _) = groups(2);
    let mut stamps = timestamps(&kinds, true);
    // The second anchor's timestamp before the first's: not a B picture's against its anchor.
    stamps[1] = -40;
    assert_eq!(verdict(&kinds, &stamps), Some((true, 6)));
    // Nor does a step forward make presentation times decoding times.
    let mut stamps = timestamps(&kinds, false);
    stamps[0] = -1_000;
    assert_eq!(verdict(&kinds, &stamps), Some((false, 6)));
}

#[test]
fn equal_timestamps_are_decoding_times() {
    // A B picture's time before its anchor's makes presentation times; one that is the same
    // doesn't.
    let mut seen = Seen::default();
    let anchor = seen.read(80);
    let b = seen.read(80);
    seen.b_picture(b);
    assert_eq!(seen.anchor(anchor), Some(true));
    let mut seen = Seen::default();
    let anchor = seen.read(80);
    let b = seen.read(79);
    seen.b_picture(b);
    assert_eq!(seen.anchor(anchor), Some(false));
}

#[test]
fn only_an_anchors_own_b_pictures_count() {
    let mut seen = Seen::default();
    let (first, second) = (seen.read(0), seen.read(40));
    // An anchor without B pictures says nothing.
    assert_eq!(seen.anchor(first), None);
    // A B picture stored before the anchor isn't one of its own.
    seen.b_picture(first);
    assert_eq!(seen.anchor(second), None);
    // Once said, the B pictures are forgotten: the next anchor needs its own.
    let (anchor, b) = (seen.read(80), seen.read(120));
    seen.b_picture(b);
    assert_eq!(seen.anchor(anchor), Some(true));
    assert_eq!(seen.anchor(anchor), None);
    // Frames no longer kept say nothing.
    let old = seen.read(160);
    for n in 0..100 {
        seen.read(200 + n);
    }
    let late = seen.read(1_000);
    seen.b_picture(late);
    assert_eq!(seen.anchor(old), None);
}

#[test]
fn b_pictures_that_come_late_are_seen_when_they_come() {
    // More frames without B pictures than are read before decoding starts, then groups with
    // them: the watch says so as it reaches them, for either kind of timestamp.
    let mut kinds = vec![Kind::I];
    kinds.extend(std::iter::repeat_n(Kind::P, SCANNED + 10));
    let late = kinds.len();
    kinds.extend(groups(2).0);
    for decoding in [true, false] {
        let stamps = timestamps(&kinds, decoding);
        let (delayed, frames) = verdict(&kinds, &stamps).unwrap();
        assert_eq!(delayed, decoding);
        assert!(frames > SCANNED && frames <= late + 6, "{frames}");
    }
}

#[test]
fn times_never_go_back_when_decoding_times_are_seen_late() {
    use crate::gpu_decode::container::Presented;
    // Places 0 to 3 timed as the pictures' own, then decoding times are seen: the places
    // after stand a frame on.
    let mut presented = Presented::new((1, 1_000));
    presented.by_place(false);
    for n in 0..8 {
        presented.read(n * 40);
    }
    let mut times: Vec<i64> = (0..4).map(|place| presented.pts(place).unwrap()).collect();
    presented.by_place(true);
    times.extend((4..7).map(|place| presented.pts(place).unwrap()));
    assert_eq!(times, [0, 40, 80, 120, 200, 240, 280]);
}

/// Each segment's pictures' times, for segments starting at `starts`, of a run from segment
/// `from` that puts pictures out at `times`.
fn segments(times: &[i64], starts: &[i64], from: usize) -> Vec<Vec<i64>> {
    let mut cuts = Cuts::new(starts.to_vec(), from);
    let mut out = vec![Vec::new(); starts.len()];
    for &time in times {
        if let Some(segment) = cuts.place(time) {
            out[segment].push(time);
        }
    }
    out
}

#[test]
fn a_run_from_a_later_segment_makes_the_segments_a_run_from_the_start_makes() {
    let (kinds, keys) = groups(6);
    for decoding in [true, false] {
        let stamps = timestamps(&kinds, decoding);
        let key_stamps: Vec<i64> = keys.iter().map(|&k| stamps[k]).collect();
        let whole = shown(&kinds, &stamps, 0, decoding);
        assert_eq!(whole.len(), kinds.len(), "every frame is a picture");
        // Segments start at each keyframe's timestamp, as a host takes them from the
        // keyframe list, and half way between.
        let mut starts: Vec<i64> = key_stamps
            .iter()
            .flat_map(|&stamp| [stamp, stamp + 160])
            .collect();
        starts.sort_unstable();
        let full = segments(&whole, &starts, 0);
        for from in 1..starts.len() {
            let said = |_: usize| Ok(Some(decoding));
            let key = start_keyframe(&key_stamps, starts[from], &said)
                .ok()
                .unwrap();
            let later = shown(&kinds, &stamps, key.map_or(0, |k| keys[k]), decoding);
            let run = segments(&later, &starts, from);
            assert_eq!(
                run[from..],
                full[from..],
                "from {from}, decoding {decoding}"
            );
            assert!(run[..from].iter().all(Vec::is_empty));
        }
    }
}

#[test]
fn the_keyframe_before_is_taken_only_for_decoding_times() {
    let stamps = [0, 360, 720];
    let never = |_: usize| -> Result<Option<bool>, Failure> { panic!("no keyframe to ask of") };
    assert_eq!(start_keyframe(&stamps, -1, &never).ok(), Some(None));
    assert_eq!(start_keyframe(&[], 100, &never).ok(), Some(None));
    for (said, expected) in [(Some(true), 1), (Some(false), 2), (None, 2)] {
        // Asked of the keyframe found, the last at or before the start.
        let asked = |found: usize| {
            assert_eq!(found, 2);
            Ok(said)
        };
        assert_eq!(
            start_keyframe(&stamps, 800, &asked).ok(),
            Some(Some(expected))
        );
        assert_eq!(
            start_keyframe(&stamps, 720, &asked).ok(),
            Some(Some(expected))
        );
    }
    // With decoding times and no keyframe before, reading starts at the file's start.
    assert_eq!(
        start_keyframe(&stamps, 100, &|_| Ok(Some(true))).ok(),
        Some(None)
    );
    let failed = start_keyframe(&stamps, 100, &|_| Err(Failure::new(5, "unread")));
    assert_eq!(failed.err().map(|f| f.code), Some(5));
}

#[test]
fn the_reading_before_decoding_stops_after_its_share_of_frames() {
    let scan = || Scan {
        watch: Watch::new(&config(), &Limits::default()).unwrap(),
        read: 0,
    };
    // No B picture: none said, at the last frame of its share and not before.
    let mut unsaid = scan();
    let i = frame(Kind::I);
    assert!(unsaid.frame(&[&i], 0).is_continue());
    let p = frame(Kind::P);
    let ended = (1..1000).find_map(|n| match unsaid.frame(&[&p], n * 40) {
        ControlFlow::Break(said) => Some((n as usize + 1, said)),
        ControlFlow::Continue(()) => None,
    });
    assert_eq!(ended, Some((SCANNED, None)));
    // B pictures: said as soon as their anchor is put out.
    let (kinds, _) = groups(2);
    let mut said = scan();
    let ended = kinds.iter().enumerate().find_map(|(n, kind)| {
        let unit = frame(*kind);
        said.frame(&[&unit], n as i64 * 40).break_value()
    });
    assert_eq!((ended, said.read), (Some(Some(true)), 6));
    // A frame the front end refuses ends it with none said.
    // A frame past the limits is refused.
    let mut small = Scan {
        watch: Watch::new(
            &config(),
            &Limits {
                max_allocation: 4,
                ..Limits::default()
            },
        )
        .unwrap(),
        read: 0,
    };
    assert_eq!(small.frame(&[&i], 0), ControlFlow::Break(None));
}

#[test]
fn a_watch_beside_decoding_tells_the_times_once_and_ends() {
    use crate::gpu_decode::container::Presented;
    let mut kinds = vec![Kind::I, Kind::P, Kind::P];
    kinds.extend(groups(1).0);
    let stamps = timestamps(&kinds, true);
    let mut presented = Presented::new((1, 1_000));
    presented.by_place(false);
    let mut watch = Watch::new(&config(), &Limits::default());
    let mut ended_at = None;
    for (n, (kind, &stamp)) in kinds.iter().zip(&stamps).enumerate() {
        presented.read(stamp);
        let unit = frame(*kind);
        watched(&mut watch, (&[&unit], stamp), &mut presented);
        if watch.is_none() && ended_at.is_none() {
            ended_at = Some(n);
            // Decoding times: place 0 now takes the second frame's time.
            assert_eq!(presented.pts(0), Some(40));
        } else if ended_at.is_none() {
            assert_eq!(presented.pts(0), Some(0));
        }
    }
    // The group's first anchor with B pictures is its second frame, put out as its fifth
    // comes and seen as the sixth starts: the stream's ninth.
    assert_eq!(ended_at, Some(8));
    // With no watch nothing changes.
    let mut none = None;
    watched(&mut none, (&[], 0), &mut presented);
    assert_eq!(presented.pts(0), Some(40));
    // A frame the front end refuses ends the watch and leaves the times as they were.
    let limits = Limits {
        max_allocation: 4,
        ..Limits::default()
    };
    let mut refused = Watch::new(&config(), &limits);
    let mut own = Presented::new((1, 1_000));
    own.by_place(false);
    own.read(0);
    let unit = frame(Kind::I);
    watched(&mut refused, (&[&unit], 0), &mut own);
    assert!(refused.is_none());
    assert_eq!(own.pts(0), Some(0));
}
