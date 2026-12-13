use std::path::Path;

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
    assert!(!part(&target, 0).exists());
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

/// Runs a copy of `streams` of `file` to `target`; its status if it fails.
fn copy_to(file: &Path, target: &Path, streams: &str) -> Result<(), u8> {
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
}

/// The files in `target`'s folder whose names start with its name.
fn beside(target: &Path) -> Vec<String> {
    let name = target.file_name().unwrap().to_string_lossy().into_owned();
    let mut found: Vec<String> = std::fs::read_dir(target.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&name))
        .collect();
    found.sort();
    found
}

#[test]
fn a_copy_that_fails_leaves_nothing_behind() {
    let target = out("refused.mkv");
    // QuickTime text subtitles, which Matroska takes only converted: refused (status 4) once the
    // temporary file has been made.
    let text = crates().join("pieria-mp4/tests/files/h264-aac-text.mp4");
    assert_eq!(copy_to(&text, &target, "2"), Err(4));
    assert_eq!(beside(&target), Vec::<String>::new());
    // A stream the file doesn't have: status 2, before anything is made.
    assert_eq!(copy_to(&text, &target, "9"), Err(2));
    assert_eq!(beside(&target), Vec::<String>::new());
}

#[test]
fn files_this_run_didnt_make_are_left_alone() {
    let text = crates().join("pieria-mp4/tests/files/h264-aac-text.mp4");
    let target = out("others.mkv");
    // Another run's temporary file, under the name a copy used to take.
    let other = PathBuf::from(format!("{}.part", target.display()));
    std::fs::write(&other, b"another copy's").unwrap();
    assert_eq!(copy_to(&text, &target, "2"), Err(4));
    assert_eq!(std::fs::read(&other).unwrap(), b"another copy's");
    // Files already holding this run's first temporary names, as a run killed under the same
    // process ID leaves them: the copy takes the next name, and leaves them as they are.
    let languages = crates().join("pieria-remux/tests/files/h264-languages.mp4");
    for n in 0..2 {
        std::fs::write(part(&target, n), b"not ours").unwrap();
    }
    copy_to(&languages, &target, "0").unwrap();
    for n in 0..2 {
        assert_eq!(std::fs::read(part(&target, n)).unwrap(), b"not ours");
        std::fs::remove_file(part(&target, n)).unwrap();
    }
    assert!(!part(&target, 2).exists());
    assert!(target.exists());
    std::fs::remove_file(&other).unwrap();
    std::fs::remove_file(&target).unwrap();
}

#[test]
fn refuses_to_write_over_its_source_and_replaces_any_other_out() {
    let languages = crates().join("pieria-remux/tests/files/h264-languages.mp4");
    let source = out("source.mp4");
    std::fs::copy(&languages, &source).unwrap();
    let before = std::fs::read(&source).unwrap();
    // By its own path, and by another spelling of it.
    let respelled = source
        .parent()
        .unwrap()
        .join(".")
        .join(source.file_name().unwrap());
    for target in [&source, &respelled] {
        assert_eq!(copy_to(&source, target, "0"), Err(2));
        assert_eq!(std::fs::read(&source).unwrap(), before);
    }
    // An OUT that's another file is replaced, as the other commands replace theirs.
    let target = out("replaced.mkv");
    std::fs::write(&target, b"an older copy").unwrap();
    copy_to(&source, &target, "0").unwrap();
    let data = std::fs::read(&target).unwrap();
    assert!(pieria_mkv::read(&data[..], &Limits::default()).is_ok());
    std::fs::remove_file(&target).unwrap();
    std::fs::remove_file(&source).unwrap();
}
