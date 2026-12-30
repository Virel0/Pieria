//! The lock the command takes before it reads a file (`docs/decisions/locked-in.md`), from outside:
//! what it says is on, that it's on before the first byte is read, and what a job leaves behind.
//! What the lock refuses is tried from inside it in `pieria-lock`'s own tests, and every other
//! test of the command runs under it.
//!
//! What this system can't lock is said to be skipped; with `PIERIA_TESTS_NEED_THE_LOCK=1` it fails.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::print_stderr,
    reason = "a test stops at the first surprise and says what it skipped"
)]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn pieria(args: &[&OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(args)
        .output()
        .unwrap()
}

fn lock() -> serde_json::Value {
    let out = pieria(&["lock".as_ref()]);
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).unwrap()
}

/// Whether `part` is on here, saying so if not.
#[cfg(target_os = "linux")]
fn on(part: &str) -> bool {
    let on = lock()[part] == true;
    let needed = std::env::var_os("PIERIA_TESTS_NEED_THE_LOCK").is_some_and(|v| v == "1");
    assert!(on || !needed, "the lock isn't on: {}", lock());
    if !on {
        eprintln!("SKIPPED, as this system can't lock that: {part}");
    }
    on
}

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(name)
}

const SONG: &str = "../pieria-flac/tests/files/level-5.flac";

/// A folder of its own for a test, removed at its end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("pieria-cli-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn names(&self) -> Vec<String> {
        let entries = std::fs::read_dir(&self.0).unwrap();
        let mut names: Vec<String> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn says_which_parts_are_on() {
    let lock = lock();
    let parts = lock.as_object().unwrap();
    let names = [
        "files",
        "full",
        "landlock",
        "network",
        "no_new_privileges",
        "programs",
    ];
    let mut told: Vec<&str> = parts.keys().map(String::as_str).collect();
    told.sort_unstable();
    assert_eq!(told, names);
    let all = lock["files"] == "full" && lock["network"] == true && lock["programs"] == true;
    assert_eq!(lock["full"], all);
    if !cfg!(target_os = "linux") {
        assert_eq!(lock["files"], "none");
        assert_eq!(lock["network"], false);
    }
}

#[test]
fn a_command_that_needs_the_lock_runs_only_under_all_of_it() {
    let song = file(SONG);
    let args = ["--require-lock", "probe"].map(OsStr::new);
    let out = pieria(&[args[0], args[1], song.as_os_str()]);
    if lock()["full"] == true {
        assert!(out.status.success());
        let plain = pieria(&[args[1], song.as_os_str()]);
        assert_eq!(out.stdout, plain.stdout);
        return;
    }
    assert_eq!(out.status.code(), Some(6));
    assert!(out.stdout.is_empty());
    let said = String::from_utf8(out.stderr).unwrap();
    assert!(said.contains("part of the lock isn't on"), "{said}");
    assert!(!said.contains("flac"), "{said}");
}

#[test]
fn one_refused_for_want_of_the_lock_leaves_no_output() {
    let folder = Folder::new("refused");
    let out = folder.0.join("out.flac");
    let song = file(SONG);
    let args: [&OsStr; 6] = [
        "--require-lock".as_ref(),
        "convert".as_ref(),
        song.as_os_str(),
        out.as_os_str(),
        "--to".as_ref(),
        "flac".as_ref(),
    ];
    let ran = pieria(&args);
    let made: &[&str] = if ran.status.success() {
        &["out.flac"]
    } else {
        &[]
    };
    assert_eq!(folder.names(), made);
}

/// `probe-source` waits for its host's first bytes: by then it's locked.
#[cfg(target_os = "linux")]
#[test]
fn its_locked_before_it_reads_a_byte() {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    if !on("network") {
        return;
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .arg("probe-source")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let status = format!("/proc/{}/status", child.id());
    let wchan = format!("/proc/{}/syscall", child.id());
    // Until it waits in a read (0 on x86-64, 63 on aarch64) of its standard input.
    let reading = if cfg!(target_arch = "x86_64") {
        "0 0x0 "
    } else {
        "63 0x0 "
    };
    let started = Instant::now();
    while !std::fs::read_to_string(&wchan).is_ok_and(|s| s.starts_with(reading)) {
        assert!(started.elapsed() < Duration::from_secs(20), "it never read");
        std::thread::sleep(Duration::from_millis(1));
    }
    let status = std::fs::read_to_string(status).unwrap();
    drop(child.stdin.take());
    let mut said = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut said).unwrap();
    child.wait().unwrap();
    assert!(status.contains("\nNoNewPrivs:\t1\n"), "{status}");
    assert!(status.contains("\nSeccomp:\t2\n"), "{status}");
    assert!(status.contains("\nThreads:\t1\n"), "{status}");
}

#[test]
fn a_failed_job_leaves_what_was_there() {
    let folder = Folder::new("failed");
    let bad = folder.0.join("bad");
    std::fs::write(&bad, b"not a media file").unwrap();
    let kept = folder.0.join("kept.flac");
    std::fs::write(&kept, b"kept").unwrap();
    let missing = folder.0.join("missing");
    let ran = |args: &[&OsStr]| pieria(args).status.code();
    let to = |format: &'static str| ["--to".as_ref(), OsStr::new(format)];
    for input in [&bad, &missing] {
        for out in ["new.mka", "new.flac"] {
            let out = folder.0.join(out);
            let [a, b] = to("mp3");
            let convert = ["convert".as_ref(), input.as_os_str(), out.as_os_str(), a, b];
            assert_ne!(ran(&convert), Some(0));
        }
        let remux: Vec<&OsStr> = ["remux".as_ref(), input.as_os_str(), kept.as_os_str()]
            .into_iter()
            .chain(["--format", "mkv"].map(OsStr::new))
            .collect();
        assert_ne!(ran(&remux), Some(0));
        let made = folder.0.join("a/b/c");
        let hls: Vec<&OsStr> = ["remux".as_ref(), input.as_os_str(), made.as_os_str()]
            .into_iter()
            .chain(["--video", "0", "--starts", "0"].map(OsStr::new))
            .collect();
        assert_ne!(ran(&hls), Some(0));
    }
    assert_eq!(folder.names(), ["bad", "kept.flac"]);
    assert_eq!(std::fs::read(&kept).unwrap(), b"kept");
}

#[test]
fn an_output_takes_the_place_of_one_there_before() {
    let folder = Folder::new("over");
    let out = folder.0.join("out");
    let song = file(SONG);
    let convert = |out: &Path| {
        let [a, b, c] = ["convert", "--to", "flac"].map(OsStr::new);
        let ran = pieria(&[a, song.as_os_str(), out.as_os_str(), b, c]);
        assert!(ran.status.success(), "{ran:?}");
    };
    convert(&out);
    let fresh = std::fs::read(&out).unwrap();
    std::fs::write(&out, vec![7; fresh.len() * 2]).unwrap();
    convert(&out);
    assert_eq!(std::fs::read(&out).unwrap(), fresh);
    // A link to a file that isn't there yet makes it, as it did without the lock.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("led-to", folder.0.join("link")).unwrap();
        convert(&folder.0.join("link"));
        assert_eq!(std::fs::read(folder.0.join("led-to")).unwrap(), fresh);
        convert(Path::new("/dev/null"));
    }
}

/// Whoever reads the command's output sees its end once the command is stopped, though the process
/// that would have finished its file is told of that only by it.
#[cfg(target_os = "linux")]
#[test]
fn a_stopped_job_holds_nobody_up() {
    use std::io::Read;
    use std::process::Stdio;
    if !on("full") {
        return;
    }
    let folder = Folder::new("stopped");
    let pipe = folder.0.join("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .arg("gpu-decode")
        .arg(&pipe)
        .arg("-o")
        .arg(folder.0.join("out"))
        .args(["--api", "cpu"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // It opens the pipe, makes its output and then waits for what never comes.
    let writer = std::fs::File::options().write(true).open(&pipe).unwrap();
    while !folder.0.join("out").exists() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    child.kill().unwrap();
    let mut said = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut said).unwrap();
    child.wait().unwrap();
    drop(writer);
}
