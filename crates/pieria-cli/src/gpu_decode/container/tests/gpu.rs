//! `gpu-decode` on a GPU: video read from Matroska, WebM and MP4 files decodes to the same
//! pictures as the elementary stream they hold, and burns in subtitles at the same times.

use super::burn::{fonts, quarters};
use super::*;
use crate::gpu_decode::{decode, options};

/// `gpu-decode INPUT -o OUT EXTRA`: the pictures written, and their size.
fn gpu_decode(input: &OsString, name: &str, extra: &[&str]) -> (Vec<u8>, [u32; 2]) {
    let output =
        std::env::temp_dir().join(format!("pieria-container-{}-{name}", std::process::id()));
    let mut args = vec![input.clone(), "-o".into(), output.clone().into_os_string()];
    args.extend(extra.iter().map(OsString::from));
    let decoded = decode(&options(&args).unwrap());
    let pictures = std::fs::read(&output);
    let _ = std::fs::remove_file(&output);
    let summary = decoded.unwrap_or_else(|f| panic!("{input:?}: {} {}", f.code, f.message));
    (
        pictures.unwrap(),
        [summary.output_width, summary.output_height],
    )
}

/// Decodes each file holding `codec` and the elementary stream it holds: the same pictures,
/// with the CRCs ffmpeg's decoder gave them.
fn same_pictures(codec: Codec) {
    for (name, stream, _, crc) in pairs().into_iter().filter(|p| p.2 == codec) {
        let (ours, [w, h]) = gpu_decode(&name, "file.yuv", &[]);
        let (theirs, _) = gpu_decode(&stream.into_os_string(), "stream.yuv", &[]);
        assert!(ours == theirs, "{name:?}");
        let picture = (w * h * 3 / 2) as usize;
        let got: Vec<u32> = ours.chunks(picture).map(crc32).collect();
        assert_eq!(got, crcs(&crc), "{name:?}");
    }
}

#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.264"]
fn decodes_the_same_h264_pictures_from_a_file_as_from_its_stream() {
    same_pictures(Codec::H264);
}

#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265"]
fn decodes_the_same_h265_pictures_from_a_file_as_from_its_stream() {
    same_pictures(Codec::H265);
}

#[test]
#[ignore = "needs a GPU that decodes AV1"]
fn decodes_the_same_av1_pictures_from_a_file_as_from_its_stream() {
    same_pictures(Codec::Av1);
}

#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265"]
fn burns_in_by_the_files_times_on_the_gpu() {
    let script = quarters();
    let ass = saved("gpu-quarters.ass", script.as_bytes());
    let fonts = fonts();
    let stream = file("hevc-open-gop-176x144.h265");
    let with = |input: &OsString, name: &str, subtitles: &OsString| {
        let extra = [
            "--subtitles",
            subtitles.to_str().unwrap(),
            "--fonts",
            &fonts,
        ];
        gpu_decode(input, name, &extra).0
    };
    let by_rate = with(&stream, "rate.yuv", &ass);
    assert!(by_rate != gpu_decode(&stream, "plain.yuv", &[]).0);
    for wrapper in ["mkv", "mp4"] {
        let input = file(&format!("hevc-open-gop-176x144.{wrapper}"));
        assert!(with(&input, "file.yuv", &ass) == by_rate, "{wrapper}");
    }
    // The script as a track of the same Matroska file, the video starting 0.5 s in.
    let (private, stored) = frames(&file("hevc-open-gop-176x144.mkv"));
    let built = Built {
        videos: vec![VideoTrack {
            codec_id: "V_MPEGH/ISO/HEVC",
            private,
            frames: stored.into_iter().map(|(t, d, _)| (500 + t, d)).collect(),
        }],
        subtitles: vec![crate::testing::ass_track("S_TEXT/ASS", &script, 500)],
        ..Built::default()
    };
    let both = saved("gpu-both.mkv", &write(&built));
    assert!(with(&both, "track.yuv", &both) == by_rate);
}
