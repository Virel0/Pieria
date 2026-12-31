//! The seccomp filter: a small program the kernel runs on the number and arguments of every system
//! call the process makes (the kernel's `userspace-api/seccomp_filter`; its instructions are
//! classic BPF's, `networking/filter`).
//!
//! It lists what is refused and lets the rest through, and answers a call newer than its list as a
//! kernel without that call would. A list of what is allowed would be tighter, but a graphics
//! driver or a newer C library that makes a call nobody listed would fail with a list like that in
//! ways that look like the file's fault. The files are Landlock's to lock, whatever the call
//! (`docs/decisions/locked-in.md`).
//!
//! Every refusal is an error number, never a signal that ends the process: libraries try calls to
//! see whether they work.

#[allow(dead_code, reason = "each build uses its own processor's table")]
mod numbers;

/// `EPERM`, for what is refused.
const EPERM: u32 = 1;
/// `EACCES`, which `socket(2)` gives where a socket isn't permitted.
pub(crate) const EACCES: u32 = 13;
/// `ENOENT`, what reaching a socket gives where nobody made it.
const ENOENT: u32 = 2;
/// `ENOSYS`, for what this kernel is to seem not to have.
const ENOSYS: u32 = 38;

/// The first number of a system call newer than this list, on both processors: Linux 6.13's. The
/// calls whose numbers mark x86-64's other table (x32, bit 30) are past it too.
const NEWER: u32 = 463;

/// `CLONE_THREAD`: what `clone` starts shares this process, so is a thread.
const CLONE_THREAD: u32 = 0x1_0000;
/// The two terminal controls that type for the person at the terminal.
const TIOCSTI: u32 = 0x5412;
const TIOCLINUX: u32 = 0x541C;

/// `AF_UNIX`, and `SOCK_SEQPACKET` alone and with `SOCK_CLOEXEC`.
const LOCAL: u32 = 1;
const IN_ORDER: [u32; 2] = [5, 0x8_0005];

/// The numbers of one processor's calls.
#[derive(Debug)]
pub(crate) struct Calls {
    /// `AUDIT_ARCH_*`: the calling convention these numbers are for.
    arch: u32,
    clone: u32,
    ioctl: u32,
    prlimit: u32,
    /// `tkill`, which names a thread of any process.
    thread_kill: u32,
    /// Calls whose first argument is the process signalled.
    to_self: &'static [u32],
    /// Opening, naming or reaching a socket of any kind, those within the machine too, and what
    /// passes messages and descriptors through one.
    sockets: &'static [u32],
    /// Those of them NVIDIA's CUDA library makes: `socket`, `connect`, `bind` and `listen`.
    cuda: [u32; 4],
    refused: &'static [u32],
    /// Calls this kernel is to seem not to have: `io_uring`, whose work a filter doesn't see, and
    /// `clone3`, whose flags one can't, after which C libraries go back to `clone`.
    absent: &'static [u32],
    // The numbers `linux/sys.rs` calls by.
    pub(crate) socket: core::ffi::c_long,
    pub(crate) close_range: core::ffi::c_long,
    pub(crate) seccomp: core::ffi::c_long,
    pub(crate) landlock_create: core::ffi::c_long,
    pub(crate) landlock_add: core::ffi::c_long,
    pub(crate) landlock_restrict: core::ffi::c_long,
}

/// This processor's.
#[cfg(target_arch = "x86_64")]
pub(crate) const HERE: Calls = numbers::X86_64;
/// This processor's.
#[cfg(target_arch = "aarch64")]
pub(crate) const HERE: Calls = numbers::AARCH64;

/// `struct sock_filter`: what to do, how many instructions to pass over if a test holds and if
/// not, and a value.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Instruction {
    code: u16,
    holds: u8,
    fails: u8,
    value: u32,
}

// The instructions used (`BPF_LD | BPF_W | BPF_ABS`, `BPF_JMP | ... | BPF_K`, `BPF_RET | BPF_K`).
const LOAD: u16 = 0x20;
const IF_EQUAL: u16 = 0x15;
const IF_AT_LEAST: u16 = 0x35;
const IF_ANY_BIT: u16 = 0x45;
const ANSWER: u16 = 0x06;

/// `SECCOMP_RET_ALLOW`, and `SECCOMP_RET_ERRNO` with the error number added.
const ALLOW: u32 = 0x7FFF_0000;
const REFUSE: u32 = 0x0005_0000;

// Where `struct seccomp_data` keeps the call's number, its calling convention, and the low halves
// of its first two arguments (both processors keep the low half first).
const NUMBER: u32 = 0;
const ARCH: u32 = 4;
const FIRST: u32 = 16;
const SECOND: u32 = 24;

fn load(at: u32) -> Instruction {
    Instruction {
        code: LOAD,
        holds: 0,
        fails: 0,
        value: at,
    }
}

fn answer(value: u32) -> Instruction {
    Instruction {
        code: ANSWER,
        holds: 0,
        fails: 0,
        value,
    }
}

/// Passes over `over` instructions unless `test` holds for `value`.
fn unless(test: u16, value: u32, over: u8) -> Instruction {
    Instruction {
        code: test,
        holds: 0,
        fails: over,
        value,
    }
}

/// The filter for the process numbered `process`, whose calls are numbered as `calls` says; with
/// `cuda`, for one that loads NVIDIA's CUDA library ([`crate::Files::cuda`]).
pub(crate) fn program(calls: &Calls, process: u32, cuda: bool) -> Vec<Instruction> {
    let mut p = Vec::with_capacity(512);
    // A call by another table (32-bit code's, on both processors) has numbers of its own.
    p.extend([
        load(ARCH),
        Instruction {
            code: IF_EQUAL,
            holds: 1,
            fails: 0,
            value: calls.arch,
        },
        answer(REFUSE | EPERM),
        load(NUMBER),
    ]);
    search(&runs(answers(calls, cuda)), process, &mut p);
    p
}

/// What to do for one call, or a run of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Do {
    Allow,
    Refuse(u32),
    /// Lets `clone` start a thread, not a process.
    Thread,
    /// Lets a signal through to this process alone, as `abort` sends.
    ToSelf,
    /// The same for bounds, whose first argument is 0 for this process too.
    OwnBounds,
    /// Refuses the two terminal controls that type.
    Control,
    /// Lets a socket be made within the machine, of the one kind CUDA makes, and no other.
    LocalSocket,
}

/// What to do for each call that isn't let through, by its number.
fn answers(calls: &Calls, cuda: bool) -> Vec<(u32, Do)> {
    let mut answers = vec![
        (calls.clone, Do::Thread),
        (calls.prlimit, Do::OwnBounds),
        (calls.ioctl, Do::Control),
        (NEWER, Do::Refuse(ENOSYS)),
    ];
    // musl's `abort` and `raise` signal their own thread this way; nothing else needs it.
    if !cfg!(target_env = "musl") {
        answers.push((calls.thread_kill, Do::Refuse(EPERM)));
    }
    let lists = [
        (calls.to_self, Do::ToSelf),
        (calls.refused, Do::Refuse(EPERM)),
        (calls.sockets, Do::Refuse(EACCES)),
        (calls.absent, Do::Refuse(ENOSYS)),
    ];
    for (numbers, what) in lists {
        answers.extend(numbers.iter().map(|&n| (n, what)));
    }
    if cuda {
        // It makes one to look for NVIDIA's sharing service, and won't start unless it can make
        // and name another, for its own children to ask it through. Nothing can be reached through
        // them: every connection is answered as if nobody were there, none that comes is taken, and
        // messages stay refused.
        let [socket, connect, bind, listen] = calls.cuda;
        for (number, what) in &mut answers {
            match *number {
                n if n == socket => *what = Do::LocalSocket,
                n if n == connect => *what = Do::Refuse(ENOENT),
                n if n == bind || n == listen => *what = Do::Allow,
                _ => {}
            }
        }
    }
    answers
}

impl Do {
    /// Adds its instructions, which end in an answer whatever the arguments.
    fn write(self, process: u32, p: &mut Vec<Instruction>) {
        match self {
            Self::Allow => p.push(answer(ALLOW)),
            Self::Refuse(error) => p.push(answer(REFUSE | error)),
            Self::Thread => p.extend([
                load(FIRST),
                unless(IF_ANY_BIT, CLONE_THREAD, 1),
                answer(ALLOW),
                answer(REFUSE | EPERM),
            ]),
            Self::ToSelf => p.extend([
                load(FIRST),
                unless(IF_EQUAL, process, 1),
                answer(ALLOW),
                answer(REFUSE | EPERM),
            ]),
            Self::OwnBounds => p.extend([
                load(FIRST),
                unless(IF_EQUAL, 0, 1),
                answer(ALLOW),
                unless(IF_EQUAL, process, 1),
                answer(ALLOW),
                answer(REFUSE | EPERM),
            ]),
            Self::Control => p.extend([
                load(SECOND),
                unless(IF_EQUAL, TIOCSTI, 1),
                answer(REFUSE | EPERM),
                unless(IF_EQUAL, TIOCLINUX, 1),
                answer(REFUSE | EPERM),
                answer(ALLOW),
            ]),
            Self::LocalSocket => p.extend([
                load(FIRST),
                unless(IF_EQUAL, LOCAL, 5),
                load(SECOND),
                unless(IF_EQUAL, IN_ORDER[0], 1),
                answer(ALLOW),
                unless(IF_EQUAL, IN_ORDER[1], 1),
                answer(ALLOW),
                answer(REFUSE | EACCES),
            ]),
        }
    }
}

/// Every number from 0 up, as runs that are done the same: the first number of each, and what to
/// do. What `answers` doesn't list is let through, up to its last, which goes for all after it.
fn runs(mut answers: Vec<(u32, Do)>) -> Vec<(u32, Do)> {
    answers.sort_unstable_by_key(|(number, _)| *number);
    let mut runs: Vec<(u32, Do)> = Vec::with_capacity(answers.len() * 2);
    let mut add = |number, what: Do| {
        if runs.last().is_none_or(|&(_, last)| last != what) {
            runs.push((number, what));
        }
    };
    let mut next = 0;
    for (number, what) in answers {
        if number > next {
            add(next, Do::Allow);
        }
        add(number, what);
        next = number.saturating_add(1);
    }
    runs
}

/// Finds the run the loaded number is in by halves. The kernel runs the filter on every number once
/// as it takes it, to know which calls always pass, so that a filter that tried each in turn would
/// take longer to put in force than everything else the lock does.
fn search(runs: &[(u32, Do)], process: u32, p: &mut Vec<Instruction>) {
    let (below, above) = runs.split_at(runs.len() / 2);
    let Some(&(first, what)) = above.first() else {
        return;
    };
    if below.is_empty() {
        return what.write(process, p);
    }
    let at = p.len();
    p.push(answer(REFUSE | EPERM));
    search(below, process, p);
    // The kernel refuses a program that jumps too far, and the lock then says it isn't on.
    let over = u8::try_from(p.len() - at - 1).unwrap_or(u8::MAX);
    if let Some(test) = p.get_mut(at) {
        *test = Instruction {
            code: IF_AT_LEAST,
            holds: over,
            fails: 0,
            value: first,
        };
    }
    search(above, process, p);
}

#[cfg(test)]
mod tests;
