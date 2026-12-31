//! The lock on Linux: Landlock ([`landlock`]), the seccomp filter ([`crate::filter`]) and the
//! process that finishes a file ([`helper`]), over the calls in [`sys`].

mod helper;
mod landlock;
#[allow(
    unsafe_code,
    reason = "the calls to the kernel, each saying why it holds"
)]
mod sys;

pub use helper::Helper;
pub use landlock::files_can_be_locked;
pub use sys::{end, keep_no_driver_caches};

use crate::filter;
use crate::{Files, Lock};

/// Locks this thread and all it starts from now on, for good: no files but `files`, no sockets, no
/// programs or processes. Files already open stay so. Call it on the process's only thread:
/// others would stay as they are.
pub fn enter(files: &Files) -> Lock {
    // Both parts need it, as this process has no privileges of its own.
    if sys::no_new_privileges().is_err() {
        return Lock::default();
    }
    let rules = landlock::rules(files).filter(|r| r.hold_for(files));
    Lock {
        no_new_privileges: true,
        landlock: rules.and_then(|r| r.enforce()),
        calls: sys::filter_calls(&filter::program(
            &filter::HERE,
            std::process::id(),
            files.cuda,
        ))
        .is_ok()
            && sys::sockets_are_refused(),
    }
}
