use std::path::PathBuf;

use super::*;

pub(crate) fn file(name: &str) -> std::ffi::OsString {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/stills")
        .join(name)
        .into_os_string()
}

#[test]
fn counts_the_clock_on_across_its_wrap() {
    assert_eq!(clock_ns(90_000, 180_000), 1_000_000_000);
    assert_eq!(clock_ns(90_000, 0), -1_000_000_000);
    // A time just past the 33-bit wrap is after one just before it.
    assert_eq!(clock_ns((1 << 33) - 90_000, 0), 1_000_000_000);
    assert_eq!(ticks_ns(90_000), 1_000_000_000);
    assert_eq!(scaled_ns(1001, (1, 24_000)), 41_708_333);
    assert_eq!(scaled_ns(-3, (1_000_000, 1_000_000_000)), -3_000_000);
}

#[test]
fn reads_a_transport_streams_video_from_its_own_start() {
    let opened = open_video(&file("mpeg2-keys-96x64.ts"), None, &Limits::default()).unwrap();
    assert_eq!(opened.codec, Codec::Mpeg2);
    assert_eq!(opened.size, (96, 64));
    assert_eq!(opened.frame_ns, 200_000_000);
    // The sound starts half a second before the video, which ffmpeg's times start from.
    assert!(opened.origin_ns - opened.start_ns >= 500_000_000);
    let mut frames = Vec::new();
    opened
        .each_frame(None, &Limits::default(), &mut |f| {
            frames.push((f.pts_ns, f.keyframe));
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    assert_eq!(frames.len(), 60);
    // ffprobe counts 19 I-pictures.
    assert_eq!(frames.iter().filter(|f| f.1).count(), 19);
    assert_eq!(frames[0], (Some(opened.origin_ns), true));
}

#[test]
fn starts_matroska_at_the_cued_keyframe_before_a_time() {
    let opened = open_video(&file("mpeg2-share-96x64.mkv"), None, &Limits::default()).unwrap();
    assert_eq!(opened.origin_ns, opened.start_ns);
    let mut first = None;
    let from = opened.start_ns + 7_000_000_000;
    opened
        .each_frame(Some(from), &Limits::default(), &mut |f| {
            first = Some((f.pts_ns, f.keyframe));
            Ok(ControlFlow::Break(()))
        })
        .unwrap();
    let (pts, keyframe) = first.unwrap();
    assert!(keyframe && pts.unwrap() <= from && pts.unwrap() > from - 2_000_000_000);
}

#[test]
fn reads_vp9_from_webm_a_chunk_at_a_time() {
    let opened = open_video(&file("vp9-share-256x144.webm"), None, &Limits::default()).unwrap();
    assert_eq!(opened.codec, Codec::Vp9);
    assert_eq!((opened.size, opened.frame_ns), ((256, 144), 200_000_000));
    let elementary = opened.elementary.as_ref().unwrap();
    let mut frames = Vec::new();
    opened
        .each_frame(None, &Limits::default(), &mut |f| {
            // Each chunk goes to the decoder whole, superframes and all.
            assert_eq!(elementary.units(&f.data).unwrap(), [f.data.as_slice()]);
            frames.push(f.keyframe);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    // ffprobe counts 60 packets, 12 of them keyframes.
    assert_eq!(frames.len(), 60);
    assert_eq!(frames.iter().filter(|&&k| k).count(), 12);
}

#[test]
fn refuses_what_stills_are_not_made_from() {
    let audio = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-flac/tests/files")
        .read_dir()
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "flac"))
        .unwrap();
    let refused = open_video(&audio.into_os_string(), None, &Limits::default());
    assert_eq!(refused.err().map(|f| f.code), Some(4));
    let ts = file("mpeg2-keys-96x64.ts");
    assert_eq!(
        open_video(&ts, Some(1), &Limits::default())
            .err()
            .map(|f| f.code),
        Some(4)
    );
}

#[test]
fn an_mp4_cut_with_an_edit_list_starts_at_a_keyframe_before_its_start() {
    let opened = open_video(&file("h264-cut-96x64.mp4"), None, &Limits::default()).unwrap();
    assert_eq!(opened.origin_ns, 0);
    let mut keys = Vec::new();
    opened
        .each_frame(None, &Limits::default(), &mut |f| {
            if f.keyframe {
                keys.push(f.pts_ns.unwrap());
            }
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    assert_eq!(keys[..2], [-1_500_000_000, 500_000_000]);
}

#[test]
fn takes_vp9s_colour_from_its_container_alone() {
    // The MP4 copy has no `colr`; its frames say BT.709 at full range, which the probe reports,
    // but stills are made as the container says: narrow range, no matrix.
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join("vp9-bt709-full-256x144.mp4")
        .into_os_string();
    let limits = Limits::default();
    let source = std::fs::File::open(&path).unwrap();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let Details::Video(video) = &report.streams[0].details else {
        panic!("not video");
    };
    assert_eq!(
        video.colour.map(|c| (c.matrix, c.full_range)),
        Some((1, Some(true)))
    );
    let opened = open_video(&path, None, &limits).unwrap();
    assert_eq!((opened.matrix, opened.full_range), (None, false));
    // The WebM file's Colour element says the same as its frames.
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/vp9-bt709-full-256x144.webm")
        .into_os_string();
    let opened = open_video(&path, None, &limits).unwrap();
    assert_eq!((opened.matrix, opened.full_range), (Some(1), true));
}

/// The transport stream `name`'s video as a program stream in a file of the test's `own`: a
/// pack for each frame, cut into packets of 500 bytes, its time in the first alone.
/// Every third frame has none.
pub(crate) fn as_program_stream(name: &str, own: &str) -> PathBuf {
    let limits = Limits::default();
    let data = std::fs::read(file(name)).unwrap();
    let ts = pieria_ts::read(&data[..], &limits).unwrap();
    let pid = ts.programs[0]
        .streams
        .iter()
        .find(|s| s.stream_type == 2)
        .unwrap()
        .pid;
    let mut out = Vec::new();
    let mut count = 0;
    pieria_ts::each_payload(&data[..], &ts, pid, &limits, |p| {
        out.extend_from_slice(&[0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8]);
        for (i, part) in p.data.chunks(500).enumerate() {
            let mut header = vec![0x80, 0, 0];
            if let (0, true, Some(t)) = (i, count % 3 != 1, p.pts) {
                header = vec![0x80, 0x80, 5];
                header.extend_from_slice(&[
                    0x21 | ((t >> 30) as u8 & 7) << 1,
                    (t >> 22) as u8,
                    1 | ((t >> 15) as u8) << 1,
                    (t >> 7) as u8,
                    1 | (t as u8) << 1,
                ]);
            }
            out.extend_from_slice(&[0, 0, 1, 0xE0]);
            out.extend_from_slice(&((header.len() + part.len()) as u16).to_be_bytes());
            out.extend_from_slice(&header);
            out.extend_from_slice(part);
        }
        count += 1;
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let path = std::env::temp_dir().join(format!("pieria-{own}-{}.vob", std::process::id()));
    std::fs::write(&path, out).unwrap();
    path
}

#[test]
fn reads_a_program_streams_frames_as_the_transport_streams() {
    let frames = |path: std::ffi::OsString| {
        let opened = open_video(&path, None, &Limits::default()).unwrap();
        let mut frames = Vec::new();
        opened
            .each_frame(None, &Limits::default(), &mut |f| {
                frames.push(f);
                Ok(ControlFlow::Continue(()))
            })
            .unwrap();
        (opened.origin_ns, opened.codec, opened.size, frames)
    };
    let name = "mpeg2-share-96x64.ts";
    let path = as_program_stream(name, "reading");
    let got = frames(path.clone().into_os_string());
    std::fs::remove_file(&path).unwrap();
    assert!(got == frames(file(name)));
}
