//! Ending without closing a graphics driver first (`docs/decisions/ending-at-once.md`). Closing NVIDIA's
//! takes a fifth of a second or more, and the system takes back all of it as the process ends.
//!
//! Only where the process is the command's own ([`own_process`]) and the job says that its outputs
//! are whole and nothing more is to be done with a driver ([`done`]) is one left open. Elsewhere, as in
//! tests, [`leave`] closes it.

use std::io::Write;
use std::sync::atomic::{AtomicU8, Ordering};

/// The process does more than this job.
const SHARED: u8 = 0;
/// It ends with the job.
const OWN: u8 = 1;
/// The job's outputs are whole.
const DONE: u8 = 2;
/// And a driver was left open.
const LEFT: u8 = 3;

static STATE: AtomicU8 = AtomicU8::new(SHARED);

/// Says that this process ends with the one job it does.
pub(crate) fn own_process() {
    STATE.store(OWN, Ordering::Relaxed);
}

/// Says that the job's outputs are whole and that it opens no driver from here on.
pub(crate) fn done() {
    let _ = STATE.compare_exchange(OWN, DONE, Ordering::Relaxed, Ordering::Relaxed);
}

/// Leaves `driver` open for the process's end if the job is [`done`], or closes it.
pub(crate) fn leave<T>(driver: T) {
    if STATE.load(Ordering::Relaxed) >= DONE {
        STATE.store(LEFT, Ordering::Relaxed);
        std::mem::forget(driver);
    }
}

/// Ends the process with `status` if a driver was left open: the driver's own threads still run, and
/// what its libraries do at a usual end would wait for them.
pub(crate) fn end(status: u8) {
    if STATE.load(Ordering::Relaxed) == LEFT {
        let _ = std::io::stdout().flush();
        pieria_lock::end(status);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    /// Tests share their process, so nothing they do leaves a driver open.
    #[test]
    fn a_driver_is_closed_where_the_process_goes_on() {
        struct Driver<'a>(&'a Cell<bool>);
        impl Drop for Driver<'_> {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }
        let closed = Cell::new(false);
        super::done();
        super::leave(Driver(&closed));
        assert!(closed.get());
        super::end(1);
    }
}
