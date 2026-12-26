//! Runs the jobs that read audio on an AVI file, and checks that they give what they give for the
//! same samples in Matroska.

#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::path::Path;
use std::process::Command;

/// What `pieria` prints when run with `args`; the exit status must be 0.
fn pieria(args: &[&str]) -> Vec<u8> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pieria"));
    let out = command.args(args).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {said}");
    out.stdout
}

#[test]
fn every_job_hears_in_avi_what_it_hears_in_matroska() {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-audio/tests/files");
    let [avi, mkv] = ["pcm-ramp.avi", "pcm-ramp.mka"].map(|n| files.join(n));
    let (avi, mkv) = (avi.to_str().unwrap(), mkv.to_str().unwrap());
    let jobs: [&[&str]; 4] = [
        &["loudness"],
        &["silence", "--noise", "0.2", "--duration", "0.1"],
        &["pcm", "--format", "s16le"],
        &[
            "pcm",
            "--format",
            "s16le",
            "--from",
            "3.1",
            "--duration",
            "1",
        ],
    ];
    for job in jobs {
        let [got, want] = [avi, mkv].map(|file| pieria(&[job, &[file]].concat()));
        assert!(!want.is_empty() && got == want, "{job:?}");
    }
    let out = std::env::temp_dir().join(format!("pieria-avi-audio-{}.flac", std::process::id()));
    let converted = [avi, mkv].map(|file| {
        pieria(&["convert", file, out.to_str().unwrap(), "--to", "flac"]);
        std::fs::read(&out).unwrap()
    });
    std::fs::remove_file(&out).unwrap();
    assert!(converted[0] == converted[1]);
}
