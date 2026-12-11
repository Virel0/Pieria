//! Burning in by a file's timestamps against burning in by the stream's frame rate, on the CPU:
//! the same subtitles drawn for the same pictures.

use pieria_gpu::picture::burn::{Bitmap, Overlays};

use super::super::super::burn::{Burner, Timing};
use super::super::super::{options, script};
use super::*;
use crate::testing::ass_track;

/// `pieria-gpu`'s burn-in script with its events in the first second: one line a quarter of a
/// second, then the orange sign from half a second, so a picture timed a frame out shows other
/// text.
pub(in super::super) fn quarters() -> String {
    let text = std::fs::read_to_string(gpu_file("burn.ass")).unwrap();
    let head = &text[..text.find("Dialogue:").unwrap()];
    format!(
        "{head}Dialogue: 0,0:00:00.00,0:00:00.25,Default,,0,0,0,,One\n\
         Dialogue: 0,0:00:00.25,0:00:00.50,Default,,0,0,0,,Two\n\
         Dialogue: 0,0:00:00.50,0:00:01.00,Sign,,0,0,0,,Three\n"
    )
}

pub(in super::super) fn fonts() -> String {
    let dir = crates().join("pieria-ass/tests/files/fonts");
    dir.to_str().unwrap().to_owned()
}

/// The subtitles `gpu-decode IN -o out.yuv EXTRA` burns in, read as the command reads them.
fn burner(input: &OsString, extra: &str, timing: Timing) -> Burner {
    let mut args = vec![input.clone(), "-o".into(), "out.yuv".into()];
    args.extend(extra.split_whitespace().map(OsString::from));
    Burner::new(script(&options(&args).unwrap()).unwrap().unwrap(), timing)
}

/// The pictures' times as `times` give them, kept as a file's are.
fn presented(times: &[i64]) -> Timing {
    let mut p = Presented::new((1, 1_000_000_000));
    for &t in times {
        p.read(t);
    }
    Timing::Presented(Rc::new(RefCell::new(p)))
}

type Drawn = Vec<(i32, i32, u32, u32, u8, Vec<u8>)>;

/// What `burner` draws on each of `pictures` 640x360 pictures, picture `i` the frame tagged
/// `i`, as a decoder of a file reports it.
fn drawn(mut burner: Burner, pictures: u64) -> Vec<Drawn> {
    (0..pictures)
        .map(|i| {
            let bitmaps: Vec<Bitmap> = burner.tagged_bitmaps(i, Some(i), [640, 360]).unwrap();
            bitmaps
                .iter()
                .map(|b| (b.x, b.y, b.width, b.height, b.alpha, b.pixels.to_vec()))
                .collect()
        })
        .collect()
}

#[test]
fn burns_in_by_the_files_times_as_by_the_streams_frame_rate() {
    let ass = saved("quarters.ass", quarters().as_bytes());
    let extra = format!("--subtitles {} --fonts {}", ass.to_str().unwrap(), fonts());
    let stream = crates()
        .join("pieria-cli/tests/files/hevc-open-gop-176x144.h265")
        .into_os_string();
    let by_rate = drawn(burner(&stream, &extra, Timing::Rate((1, 24))), 24);
    let changes = by_rate.windows(2).filter(|w| w[0] != w[1]).count();
    assert_eq!(changes, 2, "the text changes at 0.25 s and 0.5 s");
    for (name, ..) in pairs().into_iter().filter(|p| p.2 != Codec::Av1) {
        let (times, _) = output_times(&name);
        let by_file = drawn(burner(&name, &extra, presented(&times)), 24);
        assert!(by_file == by_rate, "{name:?}");
    }
    // Times at 25 fps draw other text: the seventh picture, at 0.24 s, still shows the first.
    let other: Vec<i64> = (0..24).map(|i| i * 40_000_000).collect();
    assert!(drawn(burner(&stream, &extra, presented(&other)), 24) != by_rate);
}

#[test]
fn burns_in_a_track_of_the_same_file_from_its_first_picture() {
    // The H.265 stream from 0.5 s in a Matroska file, with the script as a text track moved
    // with it: the subtitles' time zero is the first picture decoded, from either side.
    let (private, stored) = frames(&file("hevc-open-gop-176x144.mkv"));
    let script = quarters();
    let built = Built {
        videos: vec![VideoTrack {
            codec_id: "V_MPEGH/ISO/HEVC",
            private,
            frames: stored.into_iter().map(|(t, d, _)| (500 + t, d)).collect(),
        }],
        subtitles: vec![ass_track("S_TEXT/ASS", &script, 500)],
        ..Built::default()
    };
    let both = saved("both.mkv", &write(&built));
    let ass = saved("quarters.ass", script.as_bytes());
    let fonts = fonts();
    let stream = file("hevc-open-gop-176x144.h265");
    let from_file = format!("--subtitles {} --fonts {fonts}", ass.to_str().unwrap());
    let by_rate = drawn(burner(&stream, &from_file, Timing::Rate((1, 24))), 24);
    let (times, _) = output_times(&both);
    assert!(spaced(&times, 1e9 / 24.0, 500_000.0));
    // The track is stream 1, after the video; `--video-stream 0` names the video for both.
    for extra in ["", "--subtitle-stream 1", "--video-stream 0"] {
        let from_track = format!(
            "--subtitles {} --fonts {fonts} {extra}",
            both.to_str().unwrap()
        );
        let by_file = drawn(burner(&both, &from_track, presented(&times)), 24);
        assert!(by_file == by_rate, "{extra}");
    }
    // A subtitle file beside a Matroska input: `--video-stream` names the input's stream.
    let with_file = format!("{from_file} --video-stream 0");
    let by_file = drawn(burner(&both, &with_file, presented(&times)), 24);
    assert!(by_file == by_rate);
}
