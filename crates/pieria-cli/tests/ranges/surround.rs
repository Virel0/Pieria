//! Assemble a short AVC or HEVC clip with our TrueHD fixture in memory. All
//! subprocess reads still use the binary range protocol.
use super::{exchange, serve};
use pieria_core::Limits;
use pieria_mkv::{Contents, SimpleTag, Tag, TagValue, Writer, each_frame, read};
use std::io::Cursor;
use std::ops::ControlFlow;

fn clip(video: &[u8], include_audio: bool) -> Vec<u8> {
    let audio = include_bytes!("../../../pieria-headers/tests/files/truehd-5.1.mkv").as_slice();
    let limits = Limits::default();
    let v = read(video, &limits).unwrap();
    let a = read(audio, &limits).unwrap();
    assert_eq!(v.info.timestamp_scale, a.info.timestamp_scale);
    let mut tracks = [v.tracks[0].clone(), a.tracks[0].clone()];
    tracks[1].number = 2;
    tracks[0].uid = Some(100);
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
