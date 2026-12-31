//! The calls to the kernel, through the C library std links already: `syscall(2)` for those it has
//! no function for, and `prctl(2)`, `fork(2)`, `waitpid(2)`, `dup2(2)` and `_exit(2)`.

use std::ffi::{c_int, c_long, c_ulong, c_void};
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};

use crate::filter::{HERE, Instruction};

/// The error number for an argument that isn't valid.
pub(super) const EINVAL: i32 = 22;
/// The one for something not permitted, which a filter gives for a socket.
const EACCES: i32 = crate::filter::EACCES as i32;

/// `PR_SET_NO_NEW_PRIVS`.
const SET_NO_NEW_PRIVS: c_int = 38;
/// `SECCOMP_SET_MODE_FILTER`.
const SET_MODE_FILTER: c_ulong = 1;
/// `SECCOMP_FILTER_FLAG_SPEC_ALLOW`: leaves the processor's speculative store bypass on, which
/// kernels before 5.16 otherwise turn off with a filter, for the whole job. It guards a process
/// that runs somebody else's code beside secrets of its own; this one runs none.
const SPEC_ALLOW: c_ulong = 1 << 2;
/// `LANDLOCK_CREATE_RULESET_VERSION`.
const RULESET_VERSION: c_ulong = 1;
/// `LANDLOCK_RULE_PATH_BENEATH`.
const PATH_BENEATH: c_ulong = 1;

unsafe extern "C" {
    fn syscall(number: c_long, ...) -> c_long;
    fn prctl(option: c_int, ...) -> c_int;
    #[link_name = "fork"]
    fn c_fork() -> c_int;
    fn waitpid(process: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn dup2(from: c_int, to: c_int) -> c_int;
    fn _exit(status: c_int) -> !;
}

/// What a set of rules refuses: `struct landlock_ruleset_attr` as far as its third field.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Handled {
    pub(super) files: u64,
    pub(super) network: u64,
    pub(super) scoped: u64,
}

/// `struct landlock_path_beneath_attr`, which the kernel packs.
#[repr(C, packed)]
struct Beneath {
    allowed: u64,
    parent: c_int,
}

/// `struct sock_fprog`.
#[repr(C)]
struct Program {
    length: u16,
    first: *const Instruction,
}

fn checked(answer: c_long) -> io::Result<c_long> {
    if answer < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(answer)
}

/// The version of Landlock's interface this kernel has, or `None` without one.
pub(super) fn landlock_version() -> Option<u32> {
    // SAFETY: with this flag the kernel takes a null pointer and no size, and reads no memory.
    let version = unsafe {
        syscall(
            HERE.landlock_create,
            std::ptr::null::<c_void>(),
            0 as c_ulong,
            RULESET_VERSION,
        )
    };
    u32::try_from(version).ok().filter(|&v| v > 0)
}

/// A set of rules that refuses `handled`. The kernel takes a structure longer than its own where
/// what it doesn't know is zero.
pub(super) fn landlock_ruleset(handled: &Handled) -> io::Result<OwnedFd> {
    // SAFETY: the pointer is to a live structure laid out as the kernel's, of the size given, which
    // it only reads.
    let fd = checked(unsafe {
        syscall(
            HERE.landlock_create,
            std::ptr::from_ref(handled),
            size_of::<Handled>() as c_ulong,
            0 as c_ulong,
        )
    })?;
    let fd = RawFd::try_from(fd).map_err(|_| io::Error::from_raw_os_error(EINVAL))?;
    // SAFETY: the kernel just made this descriptor for this call, so nothing else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Has `rules` allow `rights` on `file`, or beneath it if it's a folder.
pub(super) fn landlock_allow(
    rules: BorrowedFd<'_>,
    file: BorrowedFd<'_>,
    rights: u64,
) -> io::Result<()> {
    let beneath = Beneath {
        allowed: rights,
        parent: file.as_raw_fd(),
    };
    // SAFETY: both descriptors are open for the call, and the pointer is to a live structure laid
    // out as the kernel's for this kind of rule, which it only reads.
    checked(unsafe {
        syscall(
            HERE.landlock_add,
            c_long::from(rules.as_raw_fd()),
            PATH_BENEATH,
            &raw const beneath,
            0 as c_ulong,
        )
    })
    .map(drop)
}

/// Holds this thread to `rules`, for good.
pub(super) fn landlock_enforce(rules: BorrowedFd<'_>) -> io::Result<()> {
    // SAFETY: the descriptor is open for the call, which takes no pointer.
    checked(unsafe {
        syscall(
            HERE.landlock_restrict,
            c_long::from(rules.as_raw_fd()),
            0 as c_ulong,
        )
    })
    .map(drop)
}

/// Keeps this thread, and all it starts, from ever gaining a privilege.
pub(super) fn no_new_privileges() -> io::Result<()> {
    let [on, unused] = [1 as c_ulong, 0];
    // SAFETY: this option takes numbers alone, the unused ones zero as the manual asks.
    let answer = unsafe { prctl(SET_NO_NEW_PRIVS, on, unused, unused, unused) };
    checked(answer.into()).map(drop)
}

/// Has the kernel run `program` on every call this thread makes from now on, and all it starts.
pub(super) fn filter_calls(program: &[Instruction]) -> io::Result<()> {
    let program = Program {
        length: u16::try_from(program.len()).map_err(|_| io::Error::from_raw_os_error(EINVAL))?,
        first: program.as_ptr(),
    };
    let install = |flags: c_ulong| {
        // SAFETY: the pointer is to a live structure laid out as the kernel's, whose own pointer is
        // to as many live instructions as it says; the kernel copies them during the call.
        checked(unsafe { syscall(HERE.seccomp, SET_MODE_FILTER, flags, &raw const program) })
    };
    // A kernel before 4.17 doesn't know the flag.
    install(SPEC_ALLOW).or_else(|_| install(0)).map(drop)
}

/// Whether opening a socket is refused as the filter refuses it: one that would reach nothing.
pub(super) fn sockets_are_refused() -> bool {
    let [local, stream, protocol] = [1 as c_long, 1, 0];
    // SAFETY: the call takes numbers alone.
    let fd = unsafe { syscall(HERE.socket, local, stream, protocol) };
    if fd < 0 {
        return io::Error::last_os_error().raw_os_error() == Some(EACCES);
    }
    if let Ok(fd) = RawFd::try_from(fd) {
        // SAFETY: the kernel just made this descriptor for the call above, so nothing else owns it.
        drop(unsafe { OwnedFd::from_raw_fd(fd) });
    }
    false
}

/// Splits this process in two: `None` in the new one, its number in this one. For a process with
/// one thread.
pub(super) fn fork() -> io::Result<Option<c_int>> {
    // SAFETY: the callers' process has one thread, so no lock of another thread's (the
    // allocator's, say) can be left held in the copy, which may then run any code.
    let process = unsafe { c_fork() };
    checked(process.into())?;
    Ok((process != 0).then_some(process))
}

/// Waits until `process`, started by [`fork`], has ended.
pub(super) fn wait(process: c_int) {
    loop {
        // SAFETY: a null status pointer is allowed, and says the status isn't wanted.
        let answer = unsafe { waitpid(process, std::ptr::null_mut(), 0) };
        if answer >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return;
        }
    }
}

/// Closes every descriptor but these two. Only for a process that ends in [`exit`], where nothing
/// that owned the others is used again.
pub(super) fn keep_only(a: RawFd, b: RawFd) -> io::Result<()> {
    let (low, high) = (a.min(b), a.max(b));
    // Its number is among those closed below, so nothing here owns it.
    let nothing = std::fs::File::open("/dev/null")?.into_raw_fd();
    let close = |from: RawFd, to: c_ulong| {
        let Ok(from) = c_ulong::try_from(from) else {
            return Ok(());
        };
        if from > to {
            return Ok(());
        }
        // SAFETY: the call takes numbers alone. What owns the descriptors closed is never used
        // again in this process, as this function's contract says.
        checked(unsafe { syscall(HERE.close_range, from, to, 0 as c_ulong) }).map(drop)
    };
    for standard in 0..3 {
        if standard != low && standard != high {
            // SAFETY: both are descriptor numbers, and the standard streams are only replaced by
            // the empty device, so whatever still names them reads and writes nothing.
            checked(unsafe { dup2(nothing, standard) }.into())?;
        }
    }
    let last = |fd: RawFd| c_ulong::try_from(fd).unwrap_or(0).saturating_sub(1);
    close(3, last(low))?;
    close((low + 1).max(3), last(high))?;
    close((high + 1).max(3), c_ulong::from(u32::MAX))
}

/// Ends this process with `status` at once, whatever its threads are doing: nothing that this program or
/// a library it loaded has set to run at its end does.
pub fn end(status: u8) -> ! {
    // SAFETY: the call takes a number and doesn't return.
    unsafe { _exit(status.into()) }
}

/// Tells the graphics drivers this process may load to keep no shader caches on disk, whatever the
/// environment says: they are in the home folder, which the lock doesn't allow.
/// To be called on the process's only thread.
pub fn keep_no_driver_caches() {
    let caches = [
        // Mesa's, then NVIDIA's for shaders and for CUDA programs.
        ("MESA_SHADER_CACHE_DISABLE", "true"),
        ("__GL_SHADER_DISK_CACHE", "0"),
        ("CUDA_CACHE_DISABLE", "1"),
    ];
    for (name, value) in caches {
        // SAFETY: the process has one thread, so none reads the environment meanwhile.
        unsafe { std::env::set_var(name, value) };
    }
}
