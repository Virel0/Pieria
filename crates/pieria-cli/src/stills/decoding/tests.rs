use super::engines::annex_b;
use super::*;
use crate::stills::reading::most_sub_layers;

mod av1;
mod hevc;
mod threads;
mod vc1;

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

/// The fixture's frames in decoding order, its two coded video sequences: the first with one
/// temporal sub-layer, which the Matroska configuration names, the second with two, its
/// sequence parameter set sent in band.
fn layered_frames() -> (Opened, Vec<Coded>) {
    use crate::stills::reading::open_video;
    use crate::stills::reading::tests::file;
    let limits = Limits::default();
    let opened = open_video(&file("hevc-layers-96x64.mkv"), None, &limits).unwrap();
    let mut frames = Vec::new();
    opened
        .each_frame(None, &limits, &mut |f| {
            frames.push(f);
            Ok(std::ops::ControlFlow::Continue(()))
        })
        .unwrap();
    (opened, frames)
}

#[test]
fn the_highest_sub_layer_is_the_most_any_sequence_parameter_set_allows() {
    let (opened, frames) = layered_frames();
    let limits = Limits::default();
    assert_eq!(opened.hevc_top_layer, Some(0));
    let e = opened.elementary.as_ref().unwrap();
    let in_band: Vec<Vec<u8>> = frames
        .iter()
        .flat_map(|f| e.units(&f.data).unwrap())
        .filter(|u| hevc_type(u) == Some(HEVC_SPS))
        .map(<[u8]>::to_vec)
        .collect();
    let configured = e.config().iter().map(Vec::as_slice);
    assert_eq!(most_sub_layers(configured.clone(), &limits), Some(0));
    // With the second sequence's beside the first's, the most is two sub-layers.
    let both = configured.chain(in_band.iter().map(Vec::as_slice));
    assert_eq!(most_sub_layers(both, &limits), Some(1));
    // A set that doesn't read leaves the highest unknown; no set, too.
    let broken: [&[u8]; 2] = [&[HEVC_SPS << 1, 1, 0xFF], &in_band[0]];
    assert_eq!(most_sub_layers(broken.into_iter(), &limits), None);
    assert_eq!(most_sub_layers(std::iter::empty(), &limits), None);
}

/// Once the stream shows a second sub-layer, a picture of the first may be referred to from
/// above it, so nothing more is left out: a `TRAIL_N` of sub-layer 0 after the second
/// sequence's start is kept, though it was left out before.
#[test]
fn stops_leaving_out_once_a_sequence_allows_more_sub_layers() {
    let (opened, frames) = layered_frames();
    let skipping = Skipping::new(&Limits::default());
    // Matroska's units, each after a 4-byte length: a TRAIL_N of sub-layer 0.
    let trail_n = [0, 0, 0, 3, 0, 1, 0x80];
    assert!(skipping.may_leave_out(&opened, &trail_n));
    let keys: Vec<usize> = (0..frames.len()).filter(|&k| frames[k].keyframe).collect();
    let second = keys[keys.len() / 2];
    let mut left_out = Vec::new();
    for (k, f) in frames.iter().enumerate() {
        if skipping.may_leave_out(&opened, &f.data) {
            left_out.push(k);
        }
    }
    assert!(
        !left_out.is_empty() && left_out.iter().all(|&k| k < second),
        "{left_out:?}"
    );
    assert!(!skipping.may_leave_out(&opened, &trail_n));
    // A picture above the configuration's highest sub-layer stops it too.
    let skipping = Skipping::new(&Limits::default());
    assert!(!skipping.may_leave_out(&opened, &[0, 0, 0, 3, 2 << 1, 2, 0x80]));
    assert!(!skipping.may_leave_out(&opened, &trail_n));
}

#[test]
fn decodes_h264_on_the_processor_bit_for_bit_at_each_frames_time() {
    use crate::gpu_decode::container::tests::{crc32, crcs};
    use crate::stills::reading::open_video;
    // Every frame of the file through `--api cpu`, on several threads: each picture as
    // `pieria-h264` alone and ffmpeg's decoder give it, at its frame's time, 24 a second.
    let limits = Limits::default();
    let files = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let want_crcs = crcs(&files.join("h264-pyramid-176x144.crc"));
    for name in ["h264-pyramid-176x144.mkv", "h264-pyramid-176x144.mp4"] {
        let opened = open_video(&files.join(name).into_os_string(), None, &limits).unwrap();
        let plan = Plan::Window {
            from_ns: opened.start_ns,
            until_ns: opened.start_ns + 10_000_000_000,
        };
        let want: Want = Rc::new(|_, _| true);
        let mut got = Vec::new();
        let mut each = |s: Shown<'_>| {
            let View::Gpu(f) = s.view else {
                panic!("{name}: not an NV12 frame")
            };
            got.push((s.pts_ns, crc32(f.data)));
            Ok(())
        };
        let api = (Api::Cpu, Some(Threads::new(3)));
        let decoder = decode(&opened, plan, api, &limits, &want, &mut each).unwrap();
        assert_eq!(decoder, "cpu");
        let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
        assert_eq!(frames, want_crcs, "{name}");
        for (n, t) in times.iter().enumerate() {
            let at = opened.start_ns + n as i64 * 1_000_000_000 / 24;
            assert!((t - at).abs() <= 1_000_000, "{name}: frame {n} at {t}");
        }
    }
}

#[test]
fn decodes_no_more_of_a_group_of_pictures_on_the_processor_than_is_measured() {
    use std::ops::ControlFlow;

    use crate::stills::reading::open_video;
    use crate::stills::reading::tests::file;
    // A group of pictures every 5 frames, each starting with an IDR picture: wanting only the
    // IDR pictures, the processor decodes them alone, each group's other frames, references
    // too, coming after the last frame wanted before the next IDR picture or the end.
    let limits = Limits::default();
    let name = file("h264-share-96x64.mkv");
    let opened = open_video(&name, None, &limits).unwrap();
    let mut keys = Vec::new();
    let mut frames = 0;
    opened
        .each_frame(None, &limits, &mut |c| {
            frames += 1;
            if c.keyframe {
                keys.push(c.pts_ns.unwrap());
            }
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    assert!(keys.len() > 1 && keys.len() < frames);
    let opened = open_video(&name, None, &limits).unwrap();
    let plan = Plan::Window {
        from_ns: opened.start_ns,
        until_ns: opened.start_ns + 60_000_000_000,
    };
    let wanted = keys.clone();
    let want: Want = Rc::new(move |t, _| wanted.contains(&t));
    let mut shown = Vec::new();
    let mut each = |s: Shown<'_>| {
        shown.push(s.pts_ns);
        Ok(())
    };
    let api = (Api::Cpu, Some(Threads::new(2)));
    let decoder = decode(&opened, plan, api, &limits, &want, &mut each).unwrap();
    assert_eq!(decoder, "cpu");
    assert_eq!(shown, keys);
}

#[test]
fn leaves_out_an_open_gops_i_picture_before_an_idr_picture_with_the_same_pictures() {
    use crate::gpu_decode::container::tests::crc32;
    use crate::stills::reading::open_video;
    use crate::stills::reading::tests::file;
    // I pictures every 3 frames at 10 fps in open GOPs, an IDR picture at 4 s. Wanting 3.4 s
    // and 4.4 s, the I picture at 3.9 s and the B-frames decoded after it come after the last
    // picture wanted before the IDR picture: left out. The pictures wanted are those of a
    // full decode.
    let limits = Limits::default();
    let name = file("h264-open-gop-96x64.mkv");
    let ms = |t: i64| (t + 500_000) / 1_000_000;
    let run = |wanted: Option<[i64; 2]>| {
        let opened = open_video(&name, None, &limits).unwrap();
        let plan = Plan::Window {
            from_ns: opened.start_ns,
            until_ns: opened.start_ns + 60_000_000_000,
        };
        let start = opened.start_ns;
        let want: Want = Rc::new(move |t, _| wanted.is_none_or(|w| w.contains(&ms(t - start))));
        let mut shown = Vec::new();
        let mut each = |s: Shown<'_>| {
            let View::Gpu(f) = s.view else {
                panic!("not an NV12 frame")
            };
            shown.push((ms(s.pts_ns - start), crc32(f.data)));
            Ok(())
        };
        let api = (Api::Cpu, Some(Threads::new(2)));
        decode(&opened, plan, api, &limits, &want, &mut each).unwrap();
        shown
    };
    let full = run(None);
    let some = run(Some([3_400, 4_400]));
    let at = |pictures: &[(i64, u32)], t| pictures.iter().find(|p| p.0 == t).copied();
    assert_eq!(full.len(), 80);
    for t in [3_400, 4_400] {
        assert!(
            at(&some, t).is_some() && at(&some, t) == at(&full, t),
            "{t} ms"
        );
    }
    for t in [3_700, 3_800, 3_900] {
        assert!(at(&full, t).is_some() && at(&some, t).is_none(), "{t} ms");
    }
}

/// VP9's keyframes decode alone and come out in order, so only those at the interval are fed,
/// as for AV1: the times ffmpeg's `showinfo` gave Melete's previews; and no VP9 frame is left
/// out of a window.
#[test]
fn feeds_the_vp9_keyframes_ffmpeg_takes_and_leaves_no_frame_out() {
    use crate::stills::reading::tests::file;
    let limits = Limits::default();
    let name = "vp9-share-256x144.webm";
    let opened = crate::stills::reading::open_video(&file(name), None, &limits).unwrap();
    let plan = Plan::Keyframes {
        every_ns: 2_000_000_000,
        from_ns: opened.origin_ns,
    }
    .for_codec(opened.codec);
    let mut picker = Picker::new(plan);
    let (mut fed, mut keyframes, mut frames) = (Vec::new(), 0, 0);
    opened
        .each_frame(None, &limits, &mut |f| {
            assert!(!disposable(&opened, &f.data));
            frames += 1;
            keyframes += usize::from(f.keyframe);
            fed.extend(times(&picker.take(f, &limits)?));
            Ok(std::ops::ControlFlow::Continue(()))
        })
        .unwrap();
    assert_eq!((frames, keyframes), (60, 12));
    let path = file(&format!("{name}.times"));
    let want: Vec<i64> = std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| (l.parse::<f64>().unwrap() * 1e9).round() as i64)
        .collect();
    let got: Vec<i64> = fed.iter().map(|t| t - opened.origin_ns).collect();
    assert_eq!(got, want);
}

/// Wanting one frame in each VP9 group of pictures, those decoded after it up to the next key
/// frame, or the end, are left out, and the ones wanted are those of a full decode.
#[test]
fn leaves_out_the_end_of_a_vp9_group_of_pictures_with_the_same_pictures() {
    use crate::gpu_decode::container::tests::crc32;
    use crate::stills::reading::tests::file;
    let limits = Limits::default();
    let name = file("vp9-share-256x144.webm");
    // A key frame every five frames.
    let run = |wanted: Option<Vec<i64>>| {
        let opened = crate::stills::reading::open_video(&name, None, &limits).unwrap();
        let plan = Plan::Window {
            from_ns: opened.start_ns,
            until_ns: opened.start_ns + 60_000_000_000,
        };
        let want: Want = Rc::new(move |t, _| wanted.as_ref().is_none_or(|w| w.contains(&t)));
        let mut shown = Vec::new();
        let mut each = |s: Shown<'_>| {
            let View::Gpu(f) = s.view else {
                panic!("not an NV12 frame")
            };
            shown.push((s.pts_ns, crc32(f.data)));
            Ok(())
        };
        let api = (Api::Cpu, Some(Threads::new(2)));
        let decoder = decode(&opened, plan, api, &limits, &want, &mut each).unwrap();
        assert_eq!(decoder, "cpu");
        shown
    };
    let full = run(None);
    assert_eq!(full.len(), 60);
    let second: Vec<_> = full.iter().copied().skip(1).step_by(5).collect();
    let some = run(Some(second.iter().map(|p| p.0).collect()));
    assert_eq!(some, second);
}
