use std::path::PathBuf;

use super::*;
use crate::stills::reading::tests::{as_program_stream, file};

fn args(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

#[test]
fn reads_its_options() {
    let o = options(&args("in.ts")).unwrap();
    assert_eq!(
        (o.start_ns, o.length_ns, o.threshold, o.width),
        (0, None, 32, 160)
    );
    let o = options(&args(
        "--start 12.5 in.ts 2 --length 30 --threshold 40 --width 320",
    ))
    .unwrap();
    assert_eq!(
        (o.start_ns, o.length_ns),
        (12_500_000_000, Some(30_000_000_000))
    );
    assert_eq!((o.stream, o.threshold, o.width), (Some(2), 40, 320));
    for wrong in [
        "",
        "a b c",
        "in --start",
        "in --start -1",
        "in --width 161",
        "in --threshold 300",
    ] {
        assert_eq!(options(&args(wrong)), None, "{wrong}");
    }
}

#[test]
fn rounds_each_time_to_its_second_halves_up() {
    assert_eq!(tick(0), 0);
    assert_eq!(tick(499_999_999), 0);
    assert_eq!(tick(500_000_000), 1);
    assert_eq!(tick(1_499_999_999), 1);
    assert_eq!(tick(12_460_000_000), 12);
}

/// The windows `make.sh` measured with ffmpeg on `name`, and each second's `t` and `pblack`.
fn ffmpeg_windows(name: &str) -> Vec<(String, String, Vec<Second>)> {
    let path = PathBuf::from(file(name));
    let text = std::fs::read_to_string(path).unwrap();
    text.lines()
        .map(|line| {
            let (window, seconds) = line.split_once(':').unwrap();
            let (start, length) = window.split_once(' ').unwrap();
            let seconds = seconds
                .split_whitespace()
                .map(|s| {
                    let (t, p) = s.split_once('=').unwrap();
                    Second {
                        t: t.parse().unwrap(),
                        pblack: p.parse().unwrap(),
                    }
                })
                .collect();
            (start.to_owned(), length.to_owned(), seconds)
        })
        .collect()
}

#[test]
fn measures_the_frames_ffmpeg_measures() {
    // Each frame's black share names it, so equal values mean the same frames were measured.
    for (name, like) in [
        ("mpeg2-share-96x64.mkv", "mpeg2-share-96x64"),
        ("mpeg2-share-96x64.ts", "mpeg2-share-96x64"),
        ("mpeg4-share-96x64.mkv", "mpeg4-share-96x64"),
        ("mpeg4-share-96x64.avi", "mpeg4-share-96x64"),
        ("mpeg4-share-96x64.wmv", "mpeg4-share-asf-96x64"),
        ("mpeg2-share-96x64.wmv", "mpeg2-share-asf-96x64"),
    ] {
        for (start, length, want) in ffmpeg_windows(&format!("{like}.blackframe")) {
            let mut command = vec![file(name)];
            command.extend(args(&format!("--start {start} --length {length}")));
            let report = measure(&options(&command).unwrap()).unwrap();
            assert_eq!(report.frames, want, "{name} from {start} for {length}");
            assert_eq!(
                (report.width, report.height, report.decoder),
                (160, 106, "cpu")
            );
        }
    }
}

#[test]
fn measures_h264_in_asf_as_ffmpeg_does() {
    for (start, length, want) in ffmpeg_windows("h264-share-asf-96x64.blackframe") {
        let mut command = vec![file("h264-share-96x64.wmv")];
        command.extend(args(&format!(
            "--api cpu --start {start} --length {length}"
        )));
        let report = measure(&options(&command).unwrap()).unwrap();
        assert_eq!(report.frames, want, "from {start} for {length}");
    }
}

#[test]
fn measures_vp8_as_ffmpeg_does() {
    for (start, length, want) in ffmpeg_windows("vp8-share-96x64.blackframe") {
        let mut command = vec![file("vp8-share-96x64.webm")];
        command.extend(args(&format!("--start {start} --length {length}")));
        let report = measure(&options(&command).unwrap()).unwrap();
        assert_eq!(report.frames, want, "from {start} for {length}");
        assert_eq!(
            (report.width, report.height, report.decoder),
            (160, 106, "cpu")
        );
    }
}

#[test]
fn measures_a_program_stream_as_the_transport_stream() {
    let path = as_program_stream("mpeg2-share-96x64.ts", "black-frames");
    let reports: Vec<_> = ffmpeg_windows("mpeg2-share-96x64.blackframe")
        .into_iter()
        .map(|(start, length, want)| {
            let mut command = vec![path.clone().into_os_string()];
            command.extend(args(&format!("--start {start} --length {length}")));
            (measure(&options(&command).unwrap()).unwrap().frames, want)
        })
        .collect();
    std::fs::remove_file(&path).unwrap();
    assert!(!reports.is_empty());
    for (got, want) in reports {
        assert_eq!(got, want);
    }
}

#[test]
fn measures_a_bt709_frame_as_ffmpegs_grey_does() {
    // Dark colours near the black level in MPEG-2 tagged BT.709, where Melete's ffmpeg's grey
    // isn't the luma: every second within a point of ffmpeg's, on the same side of Melete's
    // cut-off of 80, and most to the point.
    let (mut seconds, mut exact) = (0, 0);
    for (start, length, want) in ffmpeg_windows("mpeg2-dark709-320x180.blackframe") {
        let mut command = vec![file("mpeg2-dark709-320x180.mkv")];
        command.extend(args(&format!("--start {start} --length {length}")));
        let report = measure(&options(&command).unwrap()).unwrap();
        assert_eq!(report.frames.len(), want.len());
        for (got, want) in report.frames.iter().zip(&want) {
            assert_eq!(got.t, want.t);
            assert!(
                got.pblack.abs_diff(want.pblack) <= 1,
                "{start}: {got:?} against {want:?}"
            );
            assert_eq!(got.pblack >= 80, want.pblack >= 80);
            seconds += 1;
            exact += usize::from(got.pblack == want.pblack);
        }
    }
    assert!(exact >= EXACT_DARK, "{exact} of {seconds}");
}

/// The seconds of the dark clip measured to the point, of 25.
const EXACT_DARK: usize = 10;

#[test]
fn measures_the_frames_ffmpeg_measures_from_h264_on_the_processor() {
    // The share file's frames coded as H.264 with B-frames: every second as ffmpeg measures
    // it, on one thread and on several.
    for threads in ["1", "3"] {
        for (start, length, want) in ffmpeg_windows("h264-share-96x64.blackframe") {
            let mut command = vec![file("h264-share-96x64.mkv")];
            let flags = format!("--start {start} --length {length} --api cpu --threads {threads}");
            command.extend(args(&flags));
            let o = options(&command).unwrap();
            assert_eq!(o.api, Api::Cpu);
            let report = measure(&o).unwrap();
            assert_eq!(
                report.frames, want,
                "from {start} for {length}, {threads} threads"
            );
            assert_eq!(
                (report.width, report.height, report.decoder),
                (160, 106, "cpu")
            );
        }
    }
    // VP9 is decoded there too.
    for (start, length, want) in ffmpeg_windows("vp9-share-256x144.blackframe") {
        let mut command = vec![file("vp9-share-256x144.webm")];
        let flags = format!("--start {start} --length {length} --api cpu");
        command.extend(args(&flags));
        let report = measure(&options(&command).unwrap()).unwrap();
        assert_eq!(report.frames, want, "from {start} for {length}");
        assert_eq!(report.decoder, "cpu");
    }
}

#[test]
fn measures_the_frames_ffmpeg_measures_from_h265_on_the_processor() {
    // The share file's frames as H.265 in open GOPs, at 8 bits and at 10: windows starting past
    // the first keyframe start at a CRA picture whose leading pictures aren't decoded, and
    // every second is as ffmpeg measures it, on one thread and on several.
    for name in ["hevc-share-96x64", "hevc-share-10bit-96x64"] {
        for threads in ["1", "3"] {
            for (start, length, want) in ffmpeg_windows(&format!("{name}.blackframe")) {
                let mut command = vec![file(&format!("{name}.mkv"))];
                let flags =
                    format!("--start {start} --length {length} --api cpu --threads {threads}");
                command.extend(args(&flags));
                let report = measure(&options(&command).unwrap()).unwrap();
                assert_eq!(
                    report.frames, want,
                    "{name} from {start} for {length}, {threads} threads"
                );
                assert_eq!(
                    (report.width, report.height, report.decoder),
                    (160, 106, "cpu")
                );
            }
        }
    }
}

#[test]
fn prints_nothing_where_a_refused_h265_picture_comes_part_way() {
    use crate::testing::h265::refused_part_way_matroska;
    use crate::testing::saved;
    let mkv = saved("black-part-way-h265.mkv", &refused_part_way_matroska());
    let mut command = vec![mkv.clone()];
    command.extend(args("--api cpu"));
    let refused = measure(&options(&command).unwrap()).unwrap_err();
    assert_eq!(refused.code, 4);
    assert!(
        refused.message.contains("chroma formats"),
        "{}",
        refused.message
    );
}

#[test]
fn measures_the_frames_ffmpeg_measures_from_av1_on_the_processor() {
    // The share file's frames as AV1, at 8 bits and at 10, with hidden frames shown later: every
    // second is as ffmpeg measures it, on one thread and on several.
    for name in ["av1-share-96x64", "av1-share-10bit-96x64"] {
        for threads in ["1", "3"] {
            for (start, length, want) in ffmpeg_windows(&format!("{name}.blackframe")) {
                let mut command = vec![file(&format!("{name}.mkv"))];
                let flags =
                    format!("--start {start} --length {length} --api cpu --threads {threads}");
                command.extend(args(&flags));
                let report = measure(&options(&command).unwrap()).unwrap();
                assert_eq!(
                    report.frames, want,
                    "{name} from {start} for {length}, {threads} threads"
                );
                assert_eq!(
                    (report.width, report.height, report.decoder),
                    (160, 106, "cpu")
                );
            }
        }
    }
}

#[test]
fn prints_nothing_where_a_refused_av1_frame_comes_part_way() {
    use crate::testing::av1::refused_part_way_matroska;
    use crate::testing::saved;
    let mkv = saved("black-part-way-av1.mkv", &refused_part_way_matroska());
    let mut command = vec![mkv.clone()];
    command.extend(args("--api cpu"));
    let refused = measure(&options(&command).unwrap()).unwrap_err();
    assert_eq!(refused.code, 4);
    let message = refused.message;
    assert!(message.contains("profile other than Main"), "{message}");
}

#[test]
fn measures_what_ffmpeg_measures_where_an_open_gop_ends_at_an_idr_picture() {
    // An open GOP's I picture and the B-frames decoded after it are left out before the IDR
    // picture at 4 s (`stills::decoding::tail`): every second is still ffmpeg's.
    for threads in ["1", "3"] {
        for (start, length, want) in ffmpeg_windows("h264-open-gop-96x64.blackframe") {
            let mut command = vec![file("h264-open-gop-96x64.mkv")];
            let flags = format!("--start {start} --length {length} --api cpu --threads {threads}");
            command.extend(args(&flags));
            let report = measure(&options(&command).unwrap()).unwrap();
            assert_eq!(
                report.frames, want,
                "from {start} for {length}, {threads} threads"
            );
        }
    }
}

#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes VP9"]
fn measures_the_frames_ffmpeg_measures_from_vp9_on_the_gpu() {
    // The share frames as VP9 in WebM, through Vulkan Video named: every second as ffmpeg
    // measures it.
    for (start, length, want) in ffmpeg_windows("vp9-share-256x144.blackframe") {
        let mut command = vec![file("vp9-share-256x144.webm")];
        command.extend(args(&format!(
            "--start {start} --length {length} --api vulkan"
        )));
        let report = measure(&options(&command).unwrap()).unwrap();
        assert_eq!(report.frames, want, "from {start} for {length}");
        assert_eq!(
            (report.width, report.height, report.decoder),
            (160, 90, "vulkan")
        );
    }
}

#[test]
fn measures_the_frames_ffmpeg_measures_from_ten_bit_h264_on_any_machine() {
    // The share file's frames as High 10, which no GPU decodes: with no `--api`, on the
    // processor whatever the machine has, every second as ffmpeg measures it.
    for threads in ["", "--threads 1", "--threads 3"] {
        for (start, length, want) in ffmpeg_windows("h264-share-10bit-96x64.blackframe") {
            let mut command = vec![file("h264-share-10bit-96x64.mkv")];
            command.extend(args(&format!(
                "--start {start} --length {length} {threads}"
            )));
            let report = measure(&options(&command).unwrap()).unwrap();
            assert_eq!(report.frames, want, "from {start} for {length} {threads}");
            assert_eq!(
                (report.width, report.height, report.decoder),
                (160, 106, "cpu")
            );
        }
    }
}

#[test]
fn measures_the_frames_ffmpeg_measures_from_vp9_on_the_processor_where_no_gpu_decodes_it() {
    if vp9_choice::here(&Limits::default()).is_some() {
        return;
    }
    for threads in ["", "--threads 1", "--threads 3"] {
        for (start, length, want) in ffmpeg_windows("vp9-share-256x144.blackframe") {
            let mut command = vec![file("vp9-share-256x144.webm")];
            command.extend(args(&format!(
                "--start {start} --length {length} {threads}"
            )));
            let report = measure(&options(&command).unwrap()).unwrap();
            assert_eq!(report.frames, want, "from {start} for {length} {threads}");
            assert_eq!(
                (report.width, report.height, report.decoder),
                (160, 90, "cpu")
            );
        }
    }
}

#[test]
fn measures_a_turned_files_pictures_upright_as_ffmpeg_does() {
    for (start, length, want) in ffmpeg_windows("h264-share-turned-96x64.blackframe") {
        let mut command = vec![file("h264-share-turned-96x64.mkv")];
        command.extend(args(&format!(
            "--start {start} --length {length} --api cpu"
        )));
        let report = measure(&options(&command).unwrap()).unwrap();
        // 64 by 96, scaled to 160 across.
        assert_eq!((report.width, report.height), (160, 240));
        assert_eq!(report.frames, want, "from {start} for {length}");
    }
}
