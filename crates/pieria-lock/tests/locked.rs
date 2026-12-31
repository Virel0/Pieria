//! The lock, tried from inside: this program starts itself again for each check, takes the lock
//! there as `pieria` does, and tries what a file that had taken the process over would.
//!
//! What a kernel doesn't have is said to be skipped, not passed; with
//! `PIERIA_TESTS_NEED_THE_LOCK=1` that's a failure, for a machine known to have it all.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "a test stops at the first surprise and says what it skipped"
)]

use std::process::{Command, ExitCode, Stdio};

use pieria_lock::{Act, Files, Helper, Lock, enter};

mod inside;

/// A check, run in a process of its own given a folder of its own.
type Check = (&'static str, Needs, fn(&std::path::Path));

/// What a check needs of the kernel.
#[derive(Clone, Copy, PartialEq)]
enum Needs {
    Files,
    Calls,
}

fn main() -> ExitCode {
    let checks = inside::CHECKS;
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("inside") {
        let (name, folder) = (args.next().unwrap(), args.next().unwrap());
        let (_, _, check) = checks.iter().find(|c| c.0 == name).unwrap();
        check(folder.as_ref());
        return ExitCode::SUCCESS;
    }
    let here = inside::parts();
    let needed = std::env::var_os("PIERIA_TESTS_NEED_THE_LOCK").is_some_and(|v| v == "1");
    let mut failed = false;
    for (name, needs, _) in checks {
        let there = match needs {
            Needs::Files => here.landlock.is_some() && !here.files_in_part(),
            Needs::Calls => here.calls,
        };
        if !there {
            println!("{name}: SKIPPED, as this system can't lock that");
            failed |= needed;
            continue;
        }
        let passed = run(name);
        println!("{name}: {}", if passed { "ok" } else { "FAILED" });
        failed |= !passed;
    }
    if failed {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Runs one check in a process and folder of its own.
fn run(name: &str) -> bool {
    let folder = std::env::temp_dir().join(format!("pieria-lock-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let ran = Command::new(std::env::current_exe().unwrap())
        .args(["inside", name])
        .arg(&folder)
        .stdin(Stdio::null())
        .status()
        .unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    ran.success()
}
