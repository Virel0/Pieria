//! Drive a real command one byte range at a time, with no path in its arguments.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

fn command() -> Command {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pieria"));
    child
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    child
}

fn take<const N: usize>(pipe: &mut impl Read) -> [u8; N] {
    let mut bytes = [0; N];
    pipe.read_exact(&mut bytes).unwrap();
    bytes
}

fn serve(args: &[&str], file: &[u8]) -> Vec<u8> {
    let mut child = command().args(args).spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    input.write_all(&(file.len() as u64).to_be_bytes()).unwrap();
    let mut requests = 0;
    loop {
        let kind = take::<1>(&mut output);
        if kind == *b"J" {
            break;
        }
        assert_eq!(kind, *b"R");
        let start = u64::from_be_bytes(take(&mut output));
        let length = u32::from_be_bytes(take(&mut output));
        assert!((1..=262144).contains(&length));
        let end = start.checked_add(length.into()).unwrap();
        assert!(end <= file.len() as u64);
        input
            .write_all(&file[start as usize..end as usize])
            .unwrap();
        requests += 1;
        assert!(requests < 10000);
    }
    assert!(requests > 0);
    let mut answer = Vec::new();
    output.read_to_end(&mut answer).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    assert!(result.stderr.is_empty());
    answer
}

#[test]
fn commands_match_the_local_commands_byte_for_byte() {
    for (container, name) in [("mp4", "h264-aac-text.mp4"), ("mkv", "h264-aac-srt.mkv")] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../pieria-{container}/tests/files/{name}"));
        let file = std::fs::read(&path).unwrap();
        for (job, args) in [
            (
                "subtitles",
                &["subtitles-source", "2", "--to", "webvtt"][..],
            ),
            ("probe", &["probe-source"][..]),
            ("keyframes", &["keyframes-source"][..]),
            ("keyframes", &["keyframes-source", "0"][..]),
        ] {
            let direct = command()
                .arg(job)
                .arg(&path)
                .args(&args[1..])
                .output()
                .unwrap();
            assert!(direct.status.success());
            assert_eq!(serve(args, &file), direct.stdout);
        }
    }
}

#[test]
fn incomplete_or_invalid_input_never_produces_a_report() {
    for (input, issued_read) in [
        (b"secret".to_vec(), false),
        (1024u64.to_be_bytes().to_vec(), true),
    ] {
        let mut child = command().arg("probe-source").spawn().unwrap();
        child.stdin.take().unwrap().write_all(&input).unwrap();
        let result = child.wait_with_output().unwrap();
        assert_eq!(result.status.code(), Some(3));
        assert_eq!(result.stdout.len(), if issued_read { 13 } else { 0 });
        assert_eq!(result.stderr, b"pieria: can't read the source\n");
    }
    for args in [
        &["subtitles-source", "-1", "--to", "webvtt"][..],
        &["subtitles-source", "2", "--to", "ass"][..],
        &["subtitles-source", "2"][..],
        &["probe-source", "extra"][..],
        &["keyframes-source", "-1"][..],
        &["keyframes-source", "1", "2"][..],
    ] {
        let result = command().args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
    }
}
