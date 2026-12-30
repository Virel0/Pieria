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

/// The filter for the process numbered `process`, whose calls are numbered as `calls` says.
pub(crate) fn program(calls: &Calls, process: u32) -> Vec<Instruction> {
    // A call by another table (32-bit code's, on both processors) has numbers of its own.
    let mut p = vec![
        load(ARCH),
        Instruction {
            code: IF_EQUAL,
            holds: 1,
            fails: 0,
            value: calls.arch,
        },
        answer(REFUSE | EPERM),
        load(NUMBER),
        unless(IF_AT_LEAST, NEWER, 1),
        answer(REFUSE | ENOSYS),
    ];
    let lists = [
        (calls.refused, EPERM),
        (calls.sockets, EACCES),
        (calls.absent, ENOSYS),
    ];
    for (numbers, error) in lists {
        for &number in numbers {
            p.extend([unless(IF_EQUAL, number, 1), answer(REFUSE | error)]);
        }
    }
    // Threads, but no processes.
    p.extend([
        unless(IF_EQUAL, calls.clone, 4),
        load(FIRST),
        unless(IF_ANY_BIT, CLONE_THREAD, 1),
        answer(ALLOW),
        answer(REFUSE | EPERM),
    ]);
    // Signals to this process alone, as `abort` sends.
    for &number in calls.to_self {
        p.extend(only_for(number, &[process]));
    }
    // Its own bounds alone, which it's 0 for too.
    p.extend(only_for(calls.prlimit, &[0, process]));
    // musl's `abort` and `raise` signal their own thread this way; nothing else needs it.
    if !cfg!(target_env = "musl") {
        p.extend([
            unless(IF_EQUAL, calls.thread_kill, 1),
            answer(REFUSE | EPERM),
        ]);
    }
    p.extend([
        unless(IF_EQUAL, calls.ioctl, 5),
        load(SECOND),
        unless(IF_EQUAL, TIOCSTI, 1),
        answer(REFUSE | EPERM),
        unless(IF_EQUAL, TIOCLINUX, 1),
        answer(REFUSE | EPERM),
        answer(ALLOW),
    ]);
    p
}

/// Lets the call `number` through where its first argument is one of `allowed`, and refuses it
/// otherwise. Leaves the call's number loaded for the calls after it.
fn only_for(number: u32, allowed: &[u32]) -> Vec<Instruction> {
    let mut then = vec![load(FIRST)];
    for &value in allowed {
        then.extend([unless(IF_EQUAL, value, 1), answer(ALLOW)]);
    }
    then.push(answer(REFUSE | EPERM));
    let over = u8::try_from(then.len()).unwrap_or(u8::MAX);
    then.insert(0, unless(IF_EQUAL, number, over));
    then
}

#[cfg(test)]
mod tests;
