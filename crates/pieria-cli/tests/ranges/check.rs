//! `check-source`: the same report as `check` gives, over the host's pipes and within its limits.

use serde_json::Value;

use super::*;

fn clip(name: &str) -> (std::path::PathBuf, Vec<u8>) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-check/tests/files")
        .join(name);
    let file = std::fs::read(&path).unwrap();
    (path, file)
}

/// A report without what differs between runs.
fn report(json: &[u8]) -> Value {
    let mut report: Value = serde_json::from_slice(json).unwrap();
    report
        .as_object_mut()
        .unwrap()
        .remove("elapsed_ms")
        .unwrap();
    report
}

#[test]
fn the_host_gets_the_report_a_local_file_does() {
    for name in ["damaged.mkv", "dubs.mp4", "subtitles.mkv"] {
        let (path, file) = clip(name);
        let local = command().arg("check").arg(&path).output().unwrap();
        assert!(local.status.success());
        let (served, requests) = counted_exchange(&["check-source"], &file).unwrap();
        let served = report(&served);
        assert_eq!(served, report(&local.stdout), "{name}");
        assert_eq!(served["schema"], 1);
        // Every byte the host sent is counted, and every request.
        assert_eq!(served["reads"], requests);
        assert!(served["bytes_read"].as_u64().unwrap() <= file.len() as u64);
    }
}

#[test]
fn the_limits_the_host_sets_are_kept_and_told() {
    let (_, file) = clip("dubs.mkv");
    let told = |args: &[&str]| report(&serve(&[&["check-source"], args].concat(), &file));
    let few = told(&["--max-bytes", "100000"]);
    assert!(few["bytes_read"].as_u64().unwrap() <= 100_000);
    assert_eq!(few["max_bytes"], 100_000);
    let reasons = |r: &Value| -> Vec<String> {
        let all = r["not_told"].as_array().unwrap();
        let reason = |n: &Value| n["reason"].as_str().unwrap().to_owned();
        all.iter().map(reason).collect()
    };
    assert!(reasons(&few).contains(&"bytes".to_owned()));
    // No time at all: a report without a single request.
    let args = ["check-source", "--max-ms", "0", "--max-bytes", "1000000"];
    let mut child = command().args(args).spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(&(file.len() as u64).to_be_bytes()).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    let none = report(result.stdout.strip_prefix(b"J").unwrap());
    assert_eq!(none["bytes_read"], 0);
    assert!(none["file"].is_null());
    assert_eq!(reasons(&none), ["time"]);
}

#[test]
fn arguments_it_doesnt_know_are_refused() {
    for args in [
        &["check-source", "file"][..],
        &["check-source", "--max-bytes"][..],
        &["check-source", "--max-bytes", "-1"][..],
        &["check-source", "--max-ms", "1", "--max-ms", "2"][..],
        &["check"][..],
        &["check", "--max-ms", "1"][..],
        &["check", "one", "two"][..],
    ] {
        let result = command().args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(2), "{args:?}");
        assert!(result.stdout.is_empty());
    }
}

#[test]
fn what_isnt_media_and_a_host_that_stops_fail_without_a_report() {
    let text = b"Private words that are no media file at all.".repeat(40);
    assert_eq!(exchange(&["check-source"], &text), Err(4));
    let mut child = command().arg("check-source").spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(&1024u64.to_be_bytes()).unwrap();
    drop(input);
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(3));
    assert_eq!(result.stderr, b"pieria: can't read the source\n");
}
