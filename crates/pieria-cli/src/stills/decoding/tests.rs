use super::engines::annex_b;
use super::*;

fn frame(pts: i64, keyframe: bool) -> Coded {
    Coded {
        pts_ns: Some(pts),
        keyframe,
        data: vec![0; 4],
    }
}

fn times(frames: &[Coded]) -> Vec<i64> {
    frames.iter().filter_map(|f| f.pts_ns).collect()
}

#[test]
fn keyframes_alone_go_to_the_decoder() {
    let mut p = Picker::new(Plan::Keyframes {
        every_ns: 10,
        from_ns: 0,
    });
    let limits = Limits::default();
    assert!(p.take(frame(0, false), &limits).unwrap().is_empty());
    assert_eq!(times(&p.take(frame(10, true), &limits).unwrap()), [10]);
    assert!(p.take(frame(15, false), &limits).unwrap().is_empty());
    // A keyframe less than the interval after the last one fed isn't decoded.
    assert!(p.take(frame(19, true), &limits).unwrap().is_empty());
    assert_eq!(times(&p.take(frame(20, true), &limits).unwrap()), [20]);
    assert_eq!(p.first_key, Some(10));
    // A keyframe before the file's start, as an edit list leaves one, isn't decoded and starts
    // no interval: the next is due at once.
    let mut p = Picker::new(Plan::Keyframes {
        every_ns: 10,
        from_ns: 0,
    });
    assert!(p.take(frame(-15, true), &limits).unwrap().is_empty());
    assert_eq!(times(&p.take(frame(5, true), &limits).unwrap()), [5]);
    assert_eq!(p.first_key, Some(5));
}

#[test]
fn a_window_starts_at_the_last_keyframe_before_it_and_reads_a_second_past_it() {
    let s = 1_000_000_000;
    let mut p = Picker::new(Plan::Window {
        from_ns: 5 * s,
        until_ns: 8 * s,
    });
    let limits = Limits::default();
    // Decode order of a stream with B-frames: I P B B, one a second.
    let stream = [
        (0, true),
        (3, false),
        (1, false),
        (2, false),
        (4, true),
        (7, false),
        (5, false),
        (6, false),
        (8, true),
        (9, false),
        (10, true),
    ];
    let mut fed = Vec::new();
    for (t, key) in stream {
        fed.extend(times(&p.take(frame(t * s, key), &limits).unwrap()));
        if p.stop {
            break;
        }
    }
    let want: Vec<i64> = [4, 7, 5, 6, 8].iter().map(|t| t * s).collect();
    assert_eq!(fed, want);
    assert!(p.stop);
    assert_eq!(p.first_key, Some(4 * s));
}

#[test]
fn a_window_before_any_keyframe_waits_for_one_and_holds_within_the_limits() {
    let mut p = Picker::new(Plan::Window {
        from_ns: 0,
        until_ns: 10,
    });
    let limits = Limits::default();
    assert!(p.take(frame(5, false), &limits).unwrap().is_empty());
    assert_eq!(times(&p.take(frame(6, true), &limits).unwrap()), [6]);
    let mut p = Picker::new(Plan::Window {
        from_ns: 100,
        until_ns: 200,
    });
    let tight = Limits {
        max_allocation: 6,
        ..Limits::default()
    };
    assert!(p.take(frame(0, true), &tight).unwrap().is_empty());
    assert!(p.take(frame(1, false), &tight).is_err());
}

#[test]
fn each_picture_takes_the_earliest_time_waiting() {
    let mut w = Waiting::default();
    for t in [30, 10, 20, 20] {
        w.add(t);
    }
    assert!(w.any_between(10, 21));
    assert!(!w.any_between(20, 30));
    assert_eq!(w.earliest(), Some(10));
    assert_eq!(w.earliest(), Some(20));
    assert_eq!(w.earliest(), Some(20));
    // A frame left out before the first keyframe takes the earliest time with it...
    w.add(5);
    left_out(&mut w, Some(10), 30);
    assert_eq!(w.earliest(), Some(30));
    // ...and one left out after it, its own.
    w.add(40);
    w.add(50);
    left_out(&mut w, Some(10), 50);
    assert_eq!(w.earliest(), Some(40));
    assert_eq!(w.earliest(), None);
    let mut latest = None;
    let untimed = Coded {
        pts_ns: None,
        keyframe: false,
        data: Vec::new(),
    };
    assert_eq!(time_of(&frame(100, true), &mut latest, 40), 100);
    assert_eq!(time_of(&untimed, &mut latest, 40), 140);
}

#[test]
fn splits_a_held_annex_b_stream_into_units() {
    let data = [
        9, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2, 0, 0, 1, 0x65, 3, 0,
    ];
    assert_eq!(annex_b(&data), [&[0x67, 1][..], &[0x68, 2], &[0x65, 3]]);
    assert!(annex_b(&[1, 2, 3]).is_empty());
    assert!(annex_b(&[0, 0, 1]).is_empty());
}

#[test]
fn leaves_out_only_pictures_nothing_is_decoded_from() {
    use crate::stills::reading::open_video;
    use crate::stills::reading::tests::file;
    let limits = Limits::default();
    let mpeg2 = open_video(&file("mpeg2-share-96x64.ts"), None, &limits).unwrap();
    // A picture start code, ten bits of temporal reference, then the coding type.
    let picture = |kind: u8| vec![0, 0, 1, 0, 0, kind << 3, 0xFF];
    assert!(disposable(&mpeg2, &picture(3)));
    assert!(!disposable(&mpeg2, &picture(2)));
    assert!(!disposable(&mpeg2, &[picture(3), picture(2)].concat()));
    assert!(!disposable(&mpeg2, &[1, 2, 3]));
    let h264 = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/h264-pyramid-176x144.mkv");
    let h264 = open_video(&h264.into_os_string(), None, &limits).unwrap();
    // Matroska's NAL units, each after a 4-byte length: a slice of nal_ref_idc 0, then 2.
    let unit = |header: u8| [vec![0, 0, 0, 2], vec![header, 0x88]].concat();
    assert!(disposable(&h264, &unit(0x01)));
    assert!(!disposable(&h264, &unit(0x41)));
    assert!(!disposable(&h264, &[unit(0x01), unit(0x41)].concat()));
    // An SEI alone is no picture to leave out.
    assert!(!disposable(&h264, &unit(0x06)));
    let hevc = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/hevc-open-gop-176x144.mkv");
    let hevc = open_video(&hevc.into_os_string(), None, &limits).unwrap();
    let top = hevc.hevc_top_layer.unwrap();
    // A two-byte NAL header after a 4-byte length: the unit's type, then its temporal ID plus
    // one.
    let unit = |kind: u8, layer: u8| [vec![0, 0, 0, 3], vec![kind << 1, layer + 1, 0x80]].concat();
    for (kind, name) in [
        (0, "TRAIL_N"),
        (2, "TSA_N"),
        (4, "STSA_N"),
        (6, "RADL_N"),
        (8, "RASL_N"),
    ] {
        assert!(disposable(&hevc, &unit(kind, top)), "{name}");
    }
    for (kind, name) in [
        (1, "TRAIL_R"),
        (9, "RASL_R"),
        (10, "reserved"),
        (19, "IDR_W_RADL"),
        (21, "CRA"),
    ] {
        assert!(!disposable(&hevc, &unit(kind, top)), "{name}");
    }
    // Below the highest sub-layer, a sub-layer non-reference picture may be referred to by a
    // higher one; above it, a picture tells of another configuration.
    assert!(
        !disposable(&hevc, &unit(0, top + 1)),
        "a layer above the top"
    );
    assert!(!disposable(&hevc, &[unit(0, top), unit(1, top)].concat()));
    // A parameter set or SEI alone is no picture to leave out.
    assert!(!disposable(&hevc, &unit(39, top)));
    // From a transport stream, which has no configuration, H.265's frames are all kept.
    let mut plain = hevc;
    plain.hevc_top_layer = None;
    assert!(!disposable(&plain, &unit(0, 0)));
}

/// Leaving out a leading picture of an open GOP, while the decoder leaves out another one fed
/// beside it, takes one leading time each: here the decoder's left out took the earliest
/// (9), and leaving out the frame at 9 itself takes the next (10) rather than nothing. Taking
/// its own time alone left 10 waiting and shifted every later picture's time by a frame.
#[test]
fn a_leading_picture_left_out_takes_one_leading_time() {
    let mut w = Waiting::default();
    for t in [12, 10, 9, 11, 14, 13] {
        w.add(t);
    }
    // The keyframe at 12 is fed first; the decoder leaves out the leading picture at 10.
    left_out(&mut w, Some(12), 10);
    dropped(&mut w, Some(12), 9);
    dropped(&mut w, Some(12), 11);
    assert_eq!(w.earliest(), Some(12));
    // After the keyframe, a frame left out takes its own time.
    dropped(&mut w, Some(12), 14);
    assert_eq!(w.earliest(), Some(13));
    assert_eq!(w.earliest(), None);
}
