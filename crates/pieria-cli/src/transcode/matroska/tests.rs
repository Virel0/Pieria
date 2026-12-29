use std::ops::ControlFlow;

use pieria_core::Limits;

use super::*;
use crate::testing::{ass_track, matroska, saved};
use crate::transcode::mp4::tests::{pictures, sets};

const SCRIPT: &str = "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.10,0:00:00.30,Default,,0,0,0,,one\nDialogue: 0,0:00:00.45,0:00:00.55,Default,,0,0,0,,two\n";

#[test]
fn encodes_the_video_again_and_copies_the_rest() {
    let subtitle = ass_track("S_TEXT/ASS", SCRIPT, 0);
    let font = [("font.ttf", "font/ttf", &b"not a font"[..])];
    let source_bytes = matroska(Some(0), &subtitle, &font);
    let source_path = saved("transcode-source.mkv", &source_bytes);
    let source = std::fs::File::open(&*source_path).unwrap();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let dir = std::env::temp_dir().join(format!("pieria-transcode-mkv-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.mkv");
    let mut out: Box<dyn Output> = Box::new(MkvFile::create((&source, &mkv), 1, &path).unwrap());
    let video = VideoSetup {
        aspect: None,
        codec: VideoCodec::H264,
        size: [176, 144],
        colour: None,
    };
    out.set_streams(video, None);
    let sets = sets();
    let (first, second) = (pictures(0, 10), pictures(10, 5));
    out.write(
        &Segment {
            number: 0,
            pictures: &first,
            end_ns: 400_000_000,
            audio: &[],
            ends: true,
        },
        &sets,
    )
    .unwrap();
    out.write(
        &Segment {
            number: 1,
            pictures: &second,
            end_ns: 600_000_000,
            audio: &[],
            ends: true,
        },
        &sets,
    )
    .unwrap();
    out.finish().unwrap();
    assert!(!dir.join("out.mkv.pictures.part").exists() && !dir.join("out.mkv.part").exists());
    let written = std::fs::File::open(&path).unwrap();
    let copy = pieria_mkv::read(&written, &limits).unwrap();
    assert_eq!(copy.tracks.len(), 2);
    let video_track = &copy.tracks[0];
    assert_eq!(video_track.codec_id, "V_MPEG4/ISO/AVC");
    assert_eq!(
        video_track.codec_private,
        sets.record(VideoCodec::H264).unwrap()
    );
    let v = video_track.video.as_ref().unwrap();
    assert_eq!((v.pixel_width, v.pixel_height), (176, 144));
    assert_eq!(copy.tracks[1].codec_id, "S_TEXT/ASS");
    assert_eq!(copy.tracks[1].codec_private, mkv.tracks[1].codec_private);
    assert_eq!(copy.attachments.len(), 1);
    let mut seen = Vec::new();
    pieria_mkv::each_frame(&written, &copy, &[1, 2], None, &limits, |f| {
        seen.push((f.track, f.timestamp, f.keyframe));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let video_times: Vec<i64> = seen.iter().filter(|f| f.0 == 1).map(|f| f.1).collect();
    assert_eq!(video_times, (0..15).map(|n| n * 40).collect::<Vec<_>>());
    let subtitle_times: Vec<i64> = seen.iter().filter(|f| f.0 == 2).map(|f| f.1).collect();
    assert_eq!(subtitle_times, [100, 450]);
    // Stored in time order, the pictures among the subtitles.
    assert!(seen.windows(2).all(|w| w[0].1 <= w[1].1));
    let keyframes: Vec<i64> = seen
        .iter()
        .filter(|f| f.0 == 1 && f.2)
        .map(|f| f.1)
        .collect();
    assert_eq!(keyframes, [0, 400]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn compressed_tracks_it_cant_restore_are_refused() {
    let subtitle = ass_track("S_TEXT/ASS", SCRIPT, 0);
    let source_bytes = matroska(Some(0), &subtitle, &[]);
    let source_path = saved("transcode-encrypted.mkv", &source_bytes);
    let source = std::fs::File::open(&*source_path).unwrap();
    let mut mkv = pieria_mkv::read(&source, &Limits::default()).unwrap();
    mkv.tracks[1].encrypted = true;
    let dir = std::env::temp_dir().join(format!("pieria-transcode-mkv-enc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.mkv");
    let mut out = MkvFile::create((&source, &mkv), 1, &path).unwrap();
    out.video = Some(VideoSetup {
        aspect: None,
        codec: VideoCodec::H264,
        size: [176, 144],
        colour: None,
    });
    let refused = out.tracks(out.video.unwrap(), vec![1]);
    assert_eq!(refused.unwrap_err().code, 4);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pictures_given_another_colour_are_described_by_its_codes() {
    let subtitle = ass_track("S_TEXT/ASS", SCRIPT, 0);
    let source_bytes = matroska(Some(0), &subtitle, &[]);
    let source_path = saved("transcode-colour.mkv", &source_bytes);
    let source = std::fs::File::open(&*source_path).unwrap();
    let mkv = pieria_mkv::read(&source, &Limits::default()).unwrap();
    let path = std::env::temp_dir().join(format!(
        "pieria-transcode-colour-{}.mkv",
        std::process::id()
    ));
    let out = MkvFile::create((&source, &mkv), 1, &path).unwrap();
    let video = VideoSetup {
        aspect: None,
        codec: VideoCodec::H265,
        size: [88, 72],
        colour: Some(([1, 1, 1], false)),
    };
    let tracks = out.tracks(video, vec![1, 2, 3]).unwrap();
    let v = tracks[0].video.as_ref().unwrap();
    assert_eq!(tracks[0].codec_id, "V_MPEGH/ISO/HEVC");
    assert_eq!((v.pixel_width, v.pixel_height), (88, 72));
    let c = v.colour.unwrap();
    let codes = [
        c.primaries,
        c.transfer_characteristics,
        c.matrix_coefficients,
        c.range,
    ];
    assert_eq!(codes, [1, 1, 1, 1]);
    drop(out);
    let _ = std::fs::remove_file(crate::transcode::mp4::beside(&path, ".pictures.part"));
}

#[test]
fn a_run_that_stops_leaves_no_temporary_file() {
    let subtitle = ass_track("S_TEXT/ASS", SCRIPT, 0);
    let source_path = saved("transcode-stopped.mkv", &matroska(Some(0), &subtitle, &[]));
    let source = std::fs::File::open(&*source_path).unwrap();
    let mkv = pieria_mkv::read(&source, &Limits::default()).unwrap();
    let dir =
        std::env::temp_dir().join(format!("pieria-transcode-mkv-stop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("stopped.mkv");
    let mut out: Box<dyn Output> = Box::new(MkvFile::create((&source, &mkv), 1, &path).unwrap());
    out.set_streams(
        VideoSetup {
            aspect: None,
            codec: VideoCodec::H264,
            size: [176, 144],
            colour: None,
        },
        None,
    );
    let segment = Segment {
        number: 0,
        pictures: &pictures(0, 5),
        end_ns: 200_000_000,
        audio: &[],
        ends: true,
    };
    out.write(&segment, &sets()).unwrap();
    assert!(dir.join("stopped.mkv.pictures.part").exists());
    drop(out);
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
    assert!(left.is_empty(), "{left:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pixels_that_arent_square_give_a_display_size_where_the_source_has_none() {
    let subtitle = ass_track("S_TEXT/ASS", SCRIPT, 0);
    let source_bytes = matroska(Some(0), &subtitle, &[]);
    let source_path = saved("transcode-shape.mkv", &source_bytes);
    let source = std::fs::File::open(&*source_path).unwrap();
    let mkv = pieria_mkv::read(&source, &Limits::default()).unwrap();
    let name = format!("pieria-transcode-shape-{}.mkv", std::process::id());
    let path = std::env::temp_dir().join(name);
    let out = MkvFile::create((&source, &mkv), 1, &path).unwrap();
    for (aspect, shown) in [
        (Some([64, 45]), (Some(853), Some(480))),
        (None, (None, None)),
    ] {
        let video = VideoSetup {
            aspect,
            codec: VideoCodec::H264,
            size: [600, 480],
            colour: None,
        };
        let tracks = out.tracks(video, vec![1, 2, 3]).unwrap();
        let v = tracks[0].video.as_ref().unwrap();
        assert_eq!((v.display_width, v.display_height), shown);
    }
}

#[test]
fn a_shape_of_the_narrowest_pixels_still_has_a_display_size() {
    let subtitle = ass_track("S_TEXT/ASS", SCRIPT, 0);
    let source_bytes = matroska(Some(0), &subtitle, &[]);
    let source_path = saved("transcode-narrow.mkv", &source_bytes);
    let source = std::fs::File::open(&*source_path).unwrap();
    let mut mkv = pieria_mkv::read(&source, &Limits::default()).unwrap();
    let video = mkv.tracks[0].video.as_mut().unwrap();
    (video.display_width, video.display_height) = (None, None);
    let name = format!("pieria-transcode-narrow-{}.mkv", std::process::id());
    let path = std::env::temp_dir().join(name);
    let out = MkvFile::create((&source, &mkv), 1, &path).unwrap();
    for (aspect, wide) in [([1, u16::MAX], 1), ([64, 45], 250)] {
        let video = VideoSetup {
            aspect: Some(aspect),
            codec: VideoCodec::H264,
            size: [176, 144],
            colour: None,
        };
        let tracks = out.tracks(video, vec![1, 2, 3]).unwrap();
        let v = tracks[0].video.as_ref().unwrap();
        assert_eq!((v.display_width, v.display_height), (Some(wide), Some(144)));
    }
    drop(out);
    let _ = std::fs::remove_file(crate::transcode::mp4::beside(&path, ".pictures.part"));
}

#[test]
fn pictures_turned_already_are_shown_as_theyre_stored() {
    let subtitle = ass_track("S_TEXT/ASS", SCRIPT, 0);
    let source_path = saved("transcode-turned.mkv", &matroska(Some(0), &subtitle, &[]));
    let source = std::fs::File::open(&*source_path).unwrap();
    let mut mkv = pieria_mkv::read(&source, &Limits::default()).unwrap();
    let shown = mkv.tracks[0].video.as_mut().unwrap();
    (shown.display_width, shown.display_height) = (Some(192), Some(144));
    let projection = pieria_mkv::Projection {
        kind: 0,
        private: Vec::new(),
        yaw: 0.0,
        pitch: 0.0,
        roll: 90.0,
    };
    shown.projection = Some(projection.clone());
    let folder = std::env::temp_dir();
    let path = folder.join(format!(
        "pieria-transcode-turned-{}.mkv",
        std::process::id()
    ));
    let video = VideoSetup {
        aspect: Some([3, 4]),
        codec: VideoCodec::H264,
        size: [144, 176],
        colour: None,
    };
    let written = |turn| {
        let out = MkvFile::create((&source, &mkv), 1, &path)
            .unwrap()
            .turned(turn);
        let v = out.tracks(video, vec![1]).unwrap()[0]
            .video
            .clone()
            .unwrap();
        ((v.display_width, v.display_height), v.projection)
    };
    let turned = written(Turn::new(90, false));
    assert_eq!(turned, ((Some(144), Some(192)), None));
    // Half a turn leaves the sides as they are.
    let half = written(Turn::new(180, false));
    assert_eq!(half, ((Some(192), Some(144)), None));
    // A projection that isn't a turn stays.
    assert_eq!(written(None).1, Some(projection));
}
