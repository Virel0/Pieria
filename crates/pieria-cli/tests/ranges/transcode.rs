//! The same HLS job from a file and from a host that never supplies a path.

use std::fs;
use std::path::PathBuf;

use super::*;

fn private(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pieria-host-{name}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    dir
}

const VIDEO: &str = "--video 0 --codec h264 --api cpu --encoder cpu";
const STARTS: &str = "--starts 0,400000000,700000000";

#[test]
fn host_matches_local_from_the_start_and_after_a_seek() {
    for (name, source, cuts, extra, count) in [
        (
            "copy",
            "av-late-audio-176x144.mp4",
            STARTS,
            "--audio 1 --audio-codec copy",
            3,
        ),
        (
            "later",
            "av-late-audio-176x144.mp4",
            STARTS,
            "--from 1 --format fmp4 --offset-ms 1000 --audio 1 --audio-codec copy",
            2,
        ),
        (
            "depth",
            "hevc-main10-176x144.mkv",
            "--starts 0",
            "--height 72",
            1,
        ),
    ] {
        let dir = private(name);
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(source);
        let flags = format!("{VIDEO} {cuts} {extra}");
        let local = command()
            .current_dir(&dir)
            .arg("transcode")
            .arg(&path)
            .arg("local")
            .args(flags.split_whitespace())
            .output()
            .unwrap();
        assert!(local.status.success(), "{:?}", local.stderr);
        let job = &mut command();
        job.current_dir(&dir)
            .arg("transcode-source")
            .args(flags.split_whitespace());
        let (summary, _) = answer(job, &fs::read(path).unwrap()).unwrap();
        assert_eq!(summary, format!("{{\"segments\":{count}}}\n").as_bytes());
        let hls = dir.join("hls");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&hls).unwrap().permissions().mode() & 0o077, 0);
        }
        let files = fs::read_dir(dir.join("local")).unwrap();
        assert_eq!(files.count(), fs::read_dir(&hls).unwrap().count());
        for file in fs::read_dir(dir.join("local")).unwrap().flatten() {
            let same =
                fs::read(file.path()).unwrap() == fs::read(hls.join(file.file_name())).unwrap();
            assert!(same, "different output for {name}");
        }
        assert!(
            fs::read_to_string(hls.join("segments.m3u8"))
                .unwrap()
                .contains("#EXT-X-ENDLIST")
        );
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn refuses_other_files_and_decoded_audio_before_requesting_bytes() {
    let dir = private("flags");
    for extra in [
        "--format mkv",
        "--format mp4",
        "--starts 0 --subtitles other.srt",
        "--starts 0 --fonts other",
        "--starts 0 --audio 1",
        "--starts 0 --audio 1 --audio-codec aac",
    ] {
        let flags = format!("{VIDEO} {extra}");
        let out = command()
            .current_dir(&dir)
            .arg("transcode-source")
            .args(flags.split_whitespace())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(!dir.join("hls").exists());
    }
    fs::remove_dir(dir).unwrap();
}

#[test]
fn broken_reply_and_an_existing_directory_never_acknowledge_a_job() {
    let dir = private("refusal");
    let flags = format!("{VIDEO} {STARTS}");
    let job = &mut command();
    job.current_dir(&dir)
        .arg("transcode-source")
        .args(flags.split_whitespace());
    let mut child = job.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&100000_u64.to_be_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(out.stdout.len(), 13);
    assert_eq!(out.stdout[0], b'R');
    assert_eq!(fs::read_dir(dir.join("hls")).unwrap().count(), 0);
    let file = dir.join("hls/seg0.ts");
    fs::write(&file, b"earlier").unwrap();
    assert_eq!(answer(job, &[0; 512]), Err(1));
    assert_eq!(fs::read(&file).unwrap(), b"earlier");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_complete_short_source_can_batch_copied_audio_after_a_seek() {
    let dir = private("batch");
    let file = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/av-late-audio-176x144.mp4"),
    )
    .unwrap();
    let flags = format!("{VIDEO} {STARTS} --from 1 --audio 1 --audio-codec copy");
    let job = &mut command();
    job.current_dir(&dir)
        .args(["transcode-source", "--batch-reads"])
        .args(flags.split_whitespace());
    let (summary, requests) = answer(job, &file).unwrap();
    assert_eq!(summary, b"{\"segments\":2}\n");
    assert_eq!(requests, 1);
    assert!(!fs::read(dir.join("hls/seg1.ts")).unwrap().is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn batching_is_only_a_leading_host_option_with_copied_audio() {
    let dir = private("batch-flags");
    let audio = "--audio 1 --audio-codec copy";
    for flags in [
        format!("--batch-reads {VIDEO} {STARTS}"),
        format!("--batch-reads {VIDEO} {STARTS} --audio 1 --audio-codec aac"),
        format!("{VIDEO} {STARTS} {audio} --batch-reads"),
        format!("--batch-reads --batch-reads {VIDEO} {STARTS} {audio}"),
    ] {
        let out = command()
            .current_dir(&dir)
            .arg("transcode-source")
            .args(flags.split_whitespace())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(!dir.join("hls").exists());
    }
    fs::remove_dir(dir).unwrap();
}
