use super::*;
use crate::testing::crates;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn reads_its_options_and_refuses_ones_it_cant_use() {
    let o = options(&args(&[
        "in.mp4",
        "out.mkv",
        "--format",
        "mkv",
        "--streams",
        "2,0",
    ]))
    .unwrap();
    assert_eq!(o.file, "in.mp4");
    assert_eq!(o.out, PathBuf::from("out.mkv"));
    assert_eq!(o.streams, Some(vec![2, 0]));
    assert_eq!(
        options(&args(&["a", "b", "--format", "mkv"]))
            .unwrap()
            .streams,
        None
    );
    for bad in [
        // No format, another format, a flag twice, a list that isn't numbers, an unknown flag,
        // a flag without its value, no output.
        &["a", "b"][..],
        &["a", "b", "--format", "ts"],
        &["a", "b", "--format", "mkv", "--format", "mkv"],
        &[
            "a",
            "b",
            "--format",
            "mkv",
            "--streams",
            "0",
            "--streams",
            "1",
        ],
        &["a", "b", "--format", "mkv", "--streams", "0,x"],
        &["a", "b", "--format", "mkv", "--video", "0"],
        &["a", "b", "--format", "mkv", "--streams"],
        &["a", "--format", "mkv"],
    ] {
        assert_eq!(options(&args(bad)), None, "{bad:?}");
    }
    assert!(wanted(&args(&["a", "b", "--format", "mkv"])));
    assert!(!wanted(&args(&["a", "b", "--format", "fmp4"])));
}

/// Where a test's output goes, removed first.
fn out(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("pieria-mkv-{}-{name}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn copies_an_mp4_files_streams_into_matroska() {
    let source = crates().join("pieria-remux/tests/files/h264-languages.mp4");
    let target = out("languages.mkv");
    let list = [
        source.as_os_str(),
        target.as_os_str(),
        "--format".as_ref(),
        "mkv".as_ref(),
        "--streams".as_ref(),
        "2,0".as_ref(),
    ];
    let given: Vec<OsString> = list.iter().map(|s| s.to_os_string()).collect();
    run(&given).unwrap();
    let data = std::fs::read(&target).unwrap();
    let mkv = pieria_mkv::read(&data[..], &Limits::default()).unwrap();
    let codecs: Vec<&str> = mkv.tracks.iter().map(|t| t.codec_id.as_str()).collect();
    assert_eq!(codecs, ["A_AAC", "V_MPEG4/ISO/AVC"]);
    assert!(!part(&target).exists());
    std::fs::remove_file(&target).unwrap();
}

#[test]
fn every_video_audio_and_subtitle_stream_by_default() {
    let source = crates().join("pieria-mkv/tests/files/h264-aac-srt.mkv");
    let data = std::fs::read(&source).unwrap();
    let report = pieria_probe::probe(&data[..], &Limits::default()).unwrap();
    assert_eq!(default_streams(&report), [0, 1, 2]);
    // A QuickTime chapter list's text track is data, not a stream to copy.
    let chapters = std::fs::read(crates().join("pieria-mp4/tests/files/chapters.m4a")).unwrap();
    let report = pieria_probe::probe(&chapters[..], &Limits::default()).unwrap();
    assert_eq!(default_streams(&report), [0]);
}

#[test]
fn a_copy_that_fails_leaves_nothing_behind() {
    let run_on = |file: &std::path::Path, streams: &str, target: &std::path::Path| {
        let given: Vec<OsString> = [
            file.as_os_str(),
            target.as_os_str(),
            "--format".as_ref(),
            "mkv".as_ref(),
            "--streams".as_ref(),
            streams.as_ref(),
        ]
        .iter()
        .map(|s| s.to_os_string())
        .collect();
        run(&given).map_err(|f| f.code)
    };
    let target = out("refused.mkv");
    // QuickTime text subtitles, which Matroska takes only converted: status 4.
    let text = crates().join("pieria-mp4/tests/files/h264-aac-text.mp4");
    assert_eq!(run_on(&text, "2", &target), Err(4));
    // A stream the file doesn't have: status 2.
    assert_eq!(run_on(&text, "9", &target), Err(2));
    assert!(!target.exists() && !part(&target).exists());
}
