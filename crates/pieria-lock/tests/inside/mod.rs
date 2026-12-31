//! The checks, each in a process of its own.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Act, Check, Files, Helper, Lock, Needs, enter};

pub(crate) const CHECKS: &[Check] = &[
    ("reads-only-its-input", Needs::Files, input),
    ("writes-only-its-output", Needs::Files, output),
    ("writes-only-in-its-folder", Needs::Files, folder),
    ("opens-nothing-of-other-processes", Needs::Files, processes),
    ("keeps-what-was-open", Needs::Files, open_before),
    ("opens-again-what-was-open", Needs::Files, open_again),
    ("opens-no-socket", Needs::Calls, sockets),
    ("cuda-names-its-threads-alone", Needs::Files, cuda),
    ("starts-no-program", Needs::Calls, programs),
    ("threads-are-locked-too", Needs::Calls, threads),
    ("changes-no-modes-or-times", Needs::Calls, modes),
    ("a-helper-does-its-acts-alone", Needs::Calls, helper),
    (
        "a-helper-finishes-for-a-locked-process",
        Needs::Files,
        finishing,
    ),
];

/// Which parts this system has, from taking them.
pub(crate) fn parts() -> Lock {
    // On a thread of its own, as this process has programs to start.
    std::thread::spawn(|| enter(&Files::default()))
        .join()
        .unwrap()
}

fn refused<T>(what: &str, done: io::Result<T>) {
    match done {
        Ok(_) => panic!("{what} was allowed"),
        Err(e) => assert_eq!(e.kind(), ErrorKind::PermissionDenied, "{what}: {e}"),
    }
}

/// `folder` with an input, an output, a file beside them and a folder to write in.
fn laid_out(folder: &Path) -> [PathBuf; 4] {
    let [input, output, other, out] = ["in", "out", "other", "dir"].map(|n| folder.join(n));
    fs::write(&input, b"input").unwrap();
    fs::write(&output, b"old output").unwrap();
    fs::write(&other, b"other").unwrap();
    fs::create_dir(&out).unwrap();
    [input, output, other, out]
}

fn lock_files(files: &Files) {
    let lock = enter(files);
    assert!(lock.landlock.is_some(), "{lock:?}");
}

fn input(folder: &Path) {
    let [input, output, other, dir] = laid_out(folder);
    lock_files(&Files {
        read: vec![input.clone(), folder.join("isn't there")],
        ..Files::default()
    });
    assert_eq!(fs::read(&input).unwrap(), b"input");
    refused(
        "writing the input",
        OpenOptions::new().write(true).open(&input),
    );
    refused("emptying the input", File::create(&input));
    refused("removing the input", fs::remove_file(&input));
    refused("renaming the input", fs::rename(&input, folder.join("new")));
    refused("reading a file beside it", File::open(&other));
    refused("reading the output", File::open(&output));
    refused("listing its folder", fs::read_dir(folder));
    refused("listing another", fs::read_dir(&dir));
    for file in [
        "/etc/passwd",
        "/etc/hostname",
        "/proc/self/environ",
        "/dev/null",
    ] {
        if Path::new(file).exists() {
            refused(file, File::open(file));
        }
    }
}

fn output(folder: &Path) {
    let [input, output, other, dir] = laid_out(folder);
    lock_files(&Files {
        read: vec![input.clone()],
        write: vec![output.clone()],
        ..Files::default()
    });
    // Emptied, written, and opened again to read and write, as an MP4 file is.
    File::create(&output).unwrap().write_all(b"new").unwrap();
    let mut again = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&output)
        .unwrap();
    let mut held = Vec::new();
    again.read_to_end(&mut held).unwrap();
    assert_eq!(held, b"new");
    again.set_len(1).unwrap();
    refused(
        "writing a file beside it",
        OpenOptions::new().write(true).open(&other),
    );
    refused("emptying a file beside it", File::create(&other));
    let new = folder.join("new");
    refused("making a file beside it", File::create(&new));
    refused("making a folder beside it", fs::create_dir(&new));
    refused("linking to it", fs::hard_link(&output, &new));
    refused("linking by name", std::os::unix::fs::symlink(&other, &new));
    refused("putting it over another file", fs::rename(&output, &other));
    refused("moving it", fs::rename(&output, dir.join("out")));
    refused("removing it", fs::remove_file(&output));
    refused("removing a file beside it", fs::remove_file(&other));
    refused(
        "writing the input",
        OpenOptions::new().append(true).open(&input),
    );
    assert!(!new.exists());
}

fn folder(folder: &Path) {
    let [input, output, other, dir] = laid_out(folder);
    fs::create_dir(dir.join("below")).unwrap();
    lock_files(&Files {
        read: vec![input],
        folders: vec![dir.clone()],
        ..Files::default()
    });
    for n in 0..3 {
        let part = dir.join(format!("{n}.part"));
        fs::write(&part, b"segment").unwrap();
        fs::rename(&part, dir.join(n.to_string())).unwrap();
    }
    fs::remove_file(dir.join("1")).unwrap();
    assert_eq!(fs::read(dir.join("2")).unwrap(), b"segment");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
    refused("writing beside the folder", File::create(&output));
    refused("reading beside the folder", File::open(&other));
    refused(
        "moving a file out of it",
        fs::rename(dir.join("0"), folder.join("0")),
    );
    refused(
        "linking a file out of it",
        fs::hard_link(dir.join("0"), folder.join("0")),
    );
    refused(
        "moving a file into it",
        fs::rename(&other, dir.join("other")),
    );
    let above = dir.join("../other");
    refused("going round by its parent", File::open(above));
    refused("removing it", fs::remove_dir_all(&dir));
}

fn processes(_: &Path) {
    let parent = std::os::unix::process::parent_id();
    // This process's own folder, as a graphics driver is given.
    let own = PathBuf::from("/proc/self");
    lock_files(&Files {
        read: vec![own.clone()],
        ..Files::default()
    });
    File::open(own.join("maps")).unwrap();
    for name in ["environ", "maps", "mem", "cmdline"] {
        refused(name, File::open(format!("/proc/{parent}/{name}")));
    }
}

fn open_before(folder: &Path) {
    let [input, output, ..] = laid_out(folder);
    let mut read = File::open(&input).unwrap();
    let mut written = File::create(&output).unwrap();
    lock_files(&Files::default());
    let mut held = Vec::new();
    read.read_to_end(&mut held).unwrap();
    assert_eq!(held, b"input");
    written.write_all(b"output").unwrap();
    refused("opening it again", File::open(&input));
}

/// By its number, though its name has come to mean another file.
fn open_again(folder: &Path) {
    use std::os::fd::AsRawFd;
    let [input, _, other, _] = laid_out(folder);
    let held = File::open(&input).unwrap();
    fs::rename(&other, &input).unwrap();
    lock_files(&Files {
        open: vec![held.try_clone().unwrap()],
        ..Files::default()
    });
    let number = format!("/proc/self/fd/{}", held.as_raw_fd());
    assert_eq!(fs::read(&number).unwrap(), b"input");
    refused("writing it", File::create(&number));
    refused("the file that took its name", File::open(&input));
}

fn lock_calls() {
    let lock = enter(&Files {
        // The checks of calls are of the calls alone.
        read: vec!["/".into()],
        ..Files::default()
    });
    assert!(lock.calls, "{lock:?}");
}

/// Tries every kind of socket std can open.
fn no_sockets(folder: &Path) {
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
    refused("a TCP connection", TcpStream::connect("127.0.0.1:9"));
    refused("one by IPv6", TcpStream::connect("[::1]:9"));
    refused("a TCP listener", TcpListener::bind("127.0.0.1:0"));
    refused("a UDP socket", UdpSocket::bind("127.0.0.1:0"));
    refused(
        "a Unix connection",
        UnixStream::connect(folder.join("socket")),
    );
    refused("a Unix listener", UnixListener::bind(folder.join("socket")));
    refused("a Unix datagram socket", UnixDatagram::unbound());
    refused("a pair of sockets", UnixStream::pair());
}

fn sockets(folder: &Path) {
    lock_calls();
    no_sockets(folder);
}

fn cuda(folder: &Path) {
    let [_, _, other, _] = laid_out(folder);
    lock_files(&Files {
        cuda: true,
        ..Files::default()
    });
    // As CUDA does for each thread it starts, by a thread of the process and by the thread itself.
    let mut name = File::create("/proc/thread-self/comm").unwrap();
    name.write_all(b"named").unwrap();
    for file in ["/proc/self/comm", "/proc/self/oom_score_adj"] {
        refused(file, OpenOptions::new().write(true).open(file));
    }
    refused("another file", File::open(&other));
    no_sockets(folder);
}

fn programs(_: &Path) {
    lock_calls();
    for program in ["/bin/true", "/bin/sh", "true"] {
        refused(program, Command::new(program).spawn());
    }
    // In this process's place, with no other started.
    let error = std::os::unix::process::CommandExt::exec(&mut Command::new("/bin/true"));
    refused("a program in its place", Err::<(), _>(error));
    refused("a helper", Helper::start(Vec::new()));
}

fn threads(folder: &Path) {
    let [_, _, other, _] = laid_out(folder);
    let lock = enter(&Files::default());
    assert!(lock.calls, "{lock:?}");
    let locked = || {
        no_sockets(folder);
        refused("a program", Command::new("/bin/true").spawn());
        if lock.landlock.is_some() {
            refused("another file", File::open(&other));
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..8 {
            // Started by a locked thread's own thread, too.
            scope.spawn(|| std::thread::scope(|below| below.spawn(locked).join().unwrap()));
        }
    });
}

fn modes(folder: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let [input, ..] = laid_out(folder);
    let file = File::options().write(true).open(&input).unwrap();
    lock_calls();
    let open_to_all = fs::Permissions::from_mode(0o777);
    refused("a file's mode", fs::set_permissions(&input, open_to_all));
    refused("a file's time", file.set_modified(std::time::UNIX_EPOCH));
    refused(
        "a file's owner",
        std::os::unix::fs::chown(&input, Some(0), None),
    );
}

fn helper(folder: &Path) {
    let [input, output, other, dir] = laid_out(folder);
    let acts = [
        Act::Remove(input.clone()),
        Act::Rename(output.clone(), folder.join("done")),
        Act::RemoveFolder(dir.clone()),
        Act::Remove(folder.join("isn't there")),
    ];
    let mut helper = Helper::start(acts.to_vec()).unwrap();
    let not_given = Act::Remove(other.clone());
    assert!(helper.act(&not_given).is_none());
    for act in &acts[..3] {
        helper.act(act).unwrap().unwrap();
    }
    let missing = helper.act(&acts[3]).unwrap().unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    assert!(!input.exists() && !output.exists() && !dir.exists() && other.exists());
    assert_eq!(fs::read(folder.join("done")).unwrap(), b"old output");
}

fn finishing(folder: &Path) {
    let [_, output, other, _] = laid_out(folder);
    let part = folder.join("out.part");
    fs::write(&part, b"").unwrap();
    let act = Act::Rename(part.clone(), output.clone());
    let mut helper = Helper::start(vec![act.clone()]).unwrap();
    let lock = enter(&Files {
        write: vec![part.clone()],
        ..Files::default()
    });
    assert!(lock.full(), "{lock:?}");
    File::create(&part).unwrap().write_all(b"whole").unwrap();
    refused("renaming it itself", fs::rename(&part, &output));
    helper.act(&act).unwrap().unwrap();
    // The file is still the one it may write, by its new name.
    assert_eq!(fs::read(&output).unwrap(), b"whole");
    refused("reading a file beside it", File::open(&other));
    // Dropped, the helper is waited for, which a locked process may do.
}
