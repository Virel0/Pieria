//! Assemble a short AVC or HEVC clip with TrueHD or DTS-HD audio in memory. All
//! subprocess reads still use the binary range protocol.
use super::{exchange, serve};
use pieria_core::Limits;
use pieria_mkv::{Contents, SimpleTag, Tag, TagValue, Writer, each_frame, read};
use std::io::Cursor;
use std::ops::ControlFlow;

fn clip(video: &[u8], include_audio: bool) -> Vec<u8> {
    fixture(video, include_audio, None)
}

fn fixture(video: &[u8], include_audio: bool, avc71: Option<fn(&mut Vec<u8>)>) -> Vec<u8> {
    let audio = include_bytes!("../../../pieria-headers/tests/files/truehd-5.1.mkv").as_slice();
    let limits = Limits::default();
    let v = read(video, &limits).unwrap();
    let a = read(audio, &limits).unwrap();
    assert_eq!(v.info.timestamp_scale, a.info.timestamp_scale);
    let mut tracks = [v.tracks[0].clone(), a.tracks[0].clone()];
    tracks[1].number = 2;
    tracks[0].uid = Some(100);
    if avc71.is_some() {
        tracks[1].codec_id = "A_DTS".into();
        let info = tracks[1].audio.as_mut().unwrap();
        info.channels = 8;
        info.bit_depth = Some(16);
    }
    // An unselected track can outlast the video. A preview that used
    // the container duration would exceed the 15-second conversion cap.
    let tags = [Tag {
        target_type_value: 30,
        target_type: None,
        track_uids: vec![100],
        edition_uids: vec![],
        chapter_uids: vec![],
        attachment_uids: vec![],
        simple_tags: vec![SimpleTag {
            name: "DURATION".into(),
            language: "und".into(),
            older_language: None,
            default: true,
            default_flag: None,
            value: TagValue::String("00:00:00.100000000".into()),
            children: vec![],
        }],
    }];
    let contents = Contents {
        tracks: &tracks,
        duration_ns: Some(20_000_000_000),
        timestamp_scale: v.info.timestamp_scale,
        title: None,
        date_utc_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        chapters: &[],
        tags: &tags,
    };
    let mut writer = Writer::new(Cursor::new(Vec::new()), &contents, &limits).unwrap();
    each_frame(
        video,
        &v,
        &[tracks[0].number],
        None,
        &limits,
        |mut frame| {
            frame.timestamp = 0;
            if let Some(edit) = avc71 {
                edit(&mut frame.data);
            }
            writer.frame(frame).unwrap();
            Ok(ControlFlow::Break(()))
        },
    )
    .unwrap();
    if include_audio {
        each_frame(
            audio,
            &a,
            &[a.tracks[0].number],
            None,
            &limits,
            |mut frame| {
                frame.track = 2;
                if avc71.is_some() {
                    let data = include_bytes!("../../../pieria-dts/tests/files/xll-71.dtshd");
                    for n in 0..12 {
                        frame.timestamp = (n * 512 + 24) / 48;
                        // Four identical 512-sample frames in this fixture.
                        frame.data = data[..data.len() / 4].to_vec();
                        writer.frame(frame.clone()).unwrap();
                    }
                    return Ok(ControlFlow::Break(()));
                }
                writer.frame(frame).unwrap();
                Ok(ControlFlow::Continue(()))
            },
        )
        .unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn opt_in_surround_replaces_only_the_audio_track() {
    let hevc = include_bytes!("../../../pieria-remux/tests/files/hevc-aac.mkv");
    assert!(exchange(&["init-source", "0", "aac:1"], hevc).is_err());
    let file = clip(hevc, true);
    let info = pieria_probe::probe(&file, &Limits::default()).unwrap();
    assert_eq!(info.duration_ns, Some(20_000_000_000));
    assert_eq!(info.streams[0].duration_ns, Some(100_000_000));
    assert!(exchange(&["init-source", "0", "1"], &file).is_err());
    let map = serve(&["init-source", "0", "aac:1"], &file);
    for marker in [b"hvc1", b"mp4a", b"esds"] {
        assert!(map.windows(4).any(|w| w == marker));
    }
    let args = &["fragment-source", "0", "aac:1", "first", "end", "1"];
    let data = serve(args, &file);
    assert_eq!(data, serve(args, &file));
    assert_eq!(data.windows(4).filter(|w| *w == b"traf").count(), 2);

    let avc = include_bytes!("../../../pieria-mkv/tests/files/h264-aac-srt.mkv");
    let file = clip(avc, true);
    let data = serve(&["segment-source", "0", "aac:1", "first", "end"], &file);
    let report = pieria_probe::probe(&data, &Limits::default()).unwrap();
    assert_eq!(report.streams[0].codec, pieria_probe::Codec::H264);
    assert_eq!(report.streams[1].codec, pieria_probe::Codec::Aac);
    let pieria_probe::Details::Audio(a) = &report.streams[1].details else {
        unreachable!()
    };
    assert_eq!((a.sample_rate, a.channels), (Some(48000), Some(2)));
}

#[test]
fn missing_or_unselected_audio_cannot_succeed_as_video_alone() {
    let hevc = include_bytes!("../../../pieria-remux/tests/files/hevc-aac.mkv");
    let args = &["fragment-source", "0", "aac:1", "first", "end", "1"];
    let empty = clip(hevc, false);
    assert!(exchange(args, &empty).is_err());
    assert!(exchange(args, hevc).is_err());
    let file = clip(hevc, true);
    assert!(
        exchange(
            &["fragment-source", "0", "aac:2", "first", "end", "1"],
            &file
        )
        .is_err()
    );
    let avc = include_bytes!("../../../pieria-mkv/tests/files/h264-aac-srt.mkv");
    assert!(
        exchange(
            &["segment-source", "0", "aac:1", "first", "end"],
            &clip(avc, false)
        )
        .is_err()
    );
}

#[test]
fn six_speakers_need_an_explicit_request_on_both_muxers() {
    let hevc = include_bytes!("../../../pieria-remux/tests/files/hevc-aac.mkv");
    let avc = include_bytes!("../../../pieria-mkv/tests/files/h264-aac-srt.mkv");
    assert!(exchange(&["init-source", "0", "aac51:1"], hevc).is_err());
    let mkv = clip(hevc, true);
    let map = serve(&["init-source", "0", "aac51:1"], &mkv);
    let args = &["fragment-source", "0", "aac51:1", "first", "end", "1"];
    let fragment = serve(args, &mkv);
    assert_eq!(fragment, serve(args, &mkv));
    assert_eq!(fragment.windows(4).filter(|w| *w == b"traf").count(), 2);
    assert!(exchange(args, &clip(hevc, false)).is_err());
    let args = &["segment-source", "0", "aac51:1", "first", "end"];
    let ts = serve(args, &clip(avc, true));
    assert!(exchange(args, &clip(avc, false)).is_err());
    for file in [map, ts] {
        let report = pieria_probe::probe(&file, &Limits::default()).unwrap();
        assert_eq!(report.streams.len(), 2);
        assert_eq!(report.streams[1].codec, pieria_probe::Codec::Aac);
        let pieria_probe::Details::Audio(a) = &report.streams[1].details else {
            unreachable!()
        };
        assert_eq!((a.sample_rate, a.channels), (Some(48_000), Some(6)));
    }
}

#[test]
fn seven_one_avc_uses_a_map_and_an_idr() {
    let avc = include_bytes!("../../../pieria-mkv/tests/files/h264-aac-srt.mkv");
    let file = fixture(avc, true, Some(|_| {}));
    let init = ["init-source", "0", "aac71:1"];
    let map = serve(&init, &file);
    for tag in [b"avc1", b"avcC", b"mp4a"] {
        assert!(map.windows(4).any(|w| w == tag));
    }
    let args = ["fragment-source", "0", "aac71:1", "first", "end", "2"];
    let fragment = serve(&args, &file);
    assert_eq!(fragment, serve(&args, &file));
    assert_eq!(fragment.windows(4).filter(|w| *w == b"traf").count(), 2);
    assert!(exchange(&init, &clip(avc, true)).is_err());
    assert!(exchange(&["init-source", "0", "aac71:1", "--dolby-vision"], &file).is_err());
    assert!(exchange(&["init-source", "0", "none"], &file).is_err());

    // A Matroska cue alone need not be independently decodable.
    let open = fixture(
        avc,
        true,
        Some(|data| {
            let mut rest = data.as_mut_slice();
            loop {
                let size = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
                if rest[4] & 31 == 5 {
                    rest[4] = 0x61;
                    break;
                }
                rest = &mut rest[size + 4..];
            }
        }),
    );
    let idrs = ["keyframes-source", "0", "--avc-idr"];
    let all = ["keyframes-source", "0"];
    assert_eq!(serve(&idrs, &file), serve(&all, &file));
    assert_eq!(serve(&all, &file), serve(&all, &open));
    assert!(exchange(&idrs, &open).is_err());
    assert!(exchange(&["keyframes-source", "1", "--avc-idr"], &file).is_err());
    assert!(exchange(&args, &open).is_err());
    let changed = fixture(
        avc,
        true,
        Some(|data| {
            data.splice(0..0, [0, 0, 0, 2, 0x67, 0]);
        }),
    );
    assert!(exchange(&args, &changed).is_err());
}

#[test]
fn a_segment_past_the_end_of_the_sound_still_plays() {
    for file in [
        include_bytes!("../files/sound-inside-64x48.mkv").as_slice(),
        include_bytes!("../files/sound-inside-64x48.mp4"),
    ] {
        for cut in [["first", "1000000000"], ["3000000000", "end"]] {
            let segment = serve(&["segment-source", "0", "aac:1", cut[0], cut[1]], file);
            let report = pieria_probe::probe(&segment, &Limits::default()).unwrap();
            assert_eq!(report.streams.len(), 2, "{cut:?}");
            assert_eq!(report.streams[1].codec, pieria_probe::Codec::Aac);
        }
    }
}

#[test]
fn avc_index_drops_only_the_non_idr_cue() {
    let avc = include_bytes!("../../../pieria-mkv/tests/files/h264-aac-srt.mkv").as_slice();
    let limits = Limits::default();
    let mkv = read(avc, &limits).unwrap();
    let video = &mkv.tracks[0];
    let mut frames = pieria_mkv::first_frames(avc, &mkv, &[video.number], 2, &limits).unwrap();
    let contents = Contents {
        tracks: std::slice::from_ref(video),
        duration_ns: Some(6_000_000_000),
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        chapters: &[],
        tags: &[],
    };
    let mut writer = Writer::new(Cursor::new(Vec::new()), &contents, &limits).unwrap();
    // Mark the second picture as a cue without changing its coded slice.
    frames.push(frames[0].clone());
    for (mut frame, at) in frames.into_iter().zip([0, 2000, 4000]) {
        frame.keyframe = true;
        frame.timestamp = at;
        writer.frame(frame).unwrap();
    }
    let file = writer.finish().unwrap().into_inner();
    let times = |args: &[&str]| {
        let list: pieria_probe::KeyframeList = serde_json::from_slice(&serve(args, &file)).unwrap();
        assert_eq!(list.stream, 0);
        list.keyframes.iter().map(|k| k.pts_ns).collect::<Vec<_>>()
    };
    assert_eq!(
        times(&["keyframes-source", "0"]),
        [0, 2_000_000_000, 4_000_000_000]
    );
    assert_eq!(
        times(&["keyframes-source", "0", "--avc-idr"]),
        [0, 4_000_000_000]
    );
}

#[test]
fn mp4_avc_cuts_keep_the_edit_and_drop_an_open_group() {
    let file = include_bytes!("../../../pieria-remux/tests/files/h264-bframes.mp4").as_slice();
    let args = ["keyframes-source", "0", "--avc-idr"];
    let index = |args: &[&str], bytes: &[u8]| {
        serde_json::from_slice::<pieria_probe::KeyframeList>(&serve(args, bytes)).unwrap()
    };
    let list = index(&args, file);
    assert_eq!(list, index(&["keyframes-source", "0"], file));
    assert_eq!(list.keyframes.len(), 2);
    assert_eq!(list.keyframes[0].pts_ns, 0);
    assert_eq!(list.keyframes[0].dts_ns, Some(-167_000_000));
    assert_eq!(list.keyframes[1].pts_ns, 2_000_000_000);

    let limits = Limits::default();
    let movie = pieria_mp4::read(file, &limits).unwrap();
    let keys = pieria_mp4::keyframes(&movie.tracks[0].sample_tables, &limits).unwrap();
    let mut changed = file.to_vec();
    let at = keys[1].offset as usize + 4;
    assert_eq!(changed[at] & 31, 5);
    changed[at] = 0x61;
    assert_eq!(index(&args, &changed).keyframes, list.keyframes[..1]);
    assert_eq!(index(&["keyframes-source", "0"], &changed), list);
    // An open group at the beginning has no earlier references available.
    let start = keys[0].offset as usize;
    let sei = u32::from_be_bytes(changed[start..start + 4].try_into().unwrap());
    let first = start + 8 + sei as usize;
    assert_eq!(changed[first] & 31, 5);
    changed[first] = 0x61;
    assert!(exchange(&args, &changed).is_err());
    let fragmented = include_bytes!("../../../pieria-mp4/tests/files/h264-aac-fragmented.mp4");
    assert!(exchange(&args, fragmented).is_err());
}

#[test]
fn mp4_avc_rejects_broken_sync_tables_without_an_answer() {
    let original = include_bytes!("../../../pieria-remux/tests/files/h264-bframes.mp4");
    let args = ["keyframes-source", "0", "--avc-idr"];
    let at = original.windows(4).position(|v| v == b"stss").unwrap() + 12;
    for (first, second) in [(0u32, 25u32), (2, 25), (1, 1), (1, 49)] {
        let mut file = original.to_vec();
        file[at..at + 4].copy_from_slice(&first.to_be_bytes());
        file[at + 4..at + 8].copy_from_slice(&second.to_be_bytes());
        assert!(exchange(&args, &file).is_err());
    }
}

#[test]
fn explicit_stereo_mix_requires_the_requested_bed_on_both_muxers() {
    let hevc = include_bytes!("../../../pieria-remux/tests/files/hevc-aac.mkv");
    let avc = include_bytes!("../../../pieria-mkv/tests/files/h264-aac-srt.mkv");
    for (edit, mix, wrong) in [
        (None, "aac-mix51:1", "aac-mix71:1"),
        (
            Some((|_: &mut Vec<u8>| {}) as fn(&mut Vec<u8>)),
            "aac-mix71:1",
            "aac-mix51:1",
        ),
    ] {
        let source = fixture(hevc, true, edit);
        assert!(exchange(&["init-source", "0", wrong], &source).is_err());
        let init = serve(&["init-source", "0", mix], &source);
        let args = &["fragment-source", "0", mix, "first", "end", "1"];
        let fragment = serve(args, &source);
        assert_eq!(fragment, serve(args, &source));
        assert_eq!(fragment.windows(4).filter(|w| *w == b"traf").count(), 2);
        let source = fixture(avc, true, edit);
        let args = &["segment-source", "0", mix, "first", "end"];
        let segment = serve(args, &source);
        assert!(exchange(args, &fixture(avc, false, edit)).is_err());
        if edit.is_none() {
            // The old request keeps its original centre gain and omits LFE.
            assert_ne!(
                segment,
                serve(&["segment-source", "0", "aac:1", "first", "end"], &source)
            );
        } else {
            assert!(exchange(&["segment-source", "0", "aac:1", "first", "end"], &source).is_err());
        }
        for file in [init, segment] {
            let report = pieria_probe::probe(&file, &Limits::default()).unwrap();
            assert_eq!(report.streams.len(), 2);
            assert_eq!(report.streams[1].codec, pieria_probe::Codec::Aac);
            let pieria_probe::Details::Audio(a) = &report.streams[1].details else {
                unreachable!()
            };
            assert_eq!((a.sample_rate, a.channels), (Some(48_000), Some(2)));
            assert_eq!(a.speakers, pieria_probe::speakers::from_aac(2));
        }
    }
}
