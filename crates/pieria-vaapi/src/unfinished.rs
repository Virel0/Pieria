//! What a surface's unfinished jobs use, kept until they are done. A GPU goes on reading and
//! writing long after a job was submitted, so whatever a job uses (its context, the surfaces it
//! reads) is held by the surface it was submitted on, and let go of only once somebody waited for
//! that surface. As the last holder destroys a thing, nothing is destroyed under a job, in
//! whatever order sessions, pictures and errors come.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// The jobs submitted on one surface that nobody has waited for, each as what it uses.
pub(crate) struct Unfinished<T> {
    uses: Mutex<Vec<T>>,
    /// Held while the surface is waited for, and while a picture is submitted on it.
    claimed: Mutex<()>,
}

impl<T> Unfinished<T> {
    pub(crate) fn new() -> Self {
        Self {
            uses: Mutex::new(Vec::new()),
            claimed: Mutex::new(()),
        }
    }

    /// Keeps others from waiting until what is given is dropped.
    pub(crate) fn claim(&self) -> MutexGuard<'_, ()> {
        lock(&self.claimed)
    }

    /// Notes a job that uses `uses`: before it is submitted, so that one that fails part way
    /// counts too.
    pub(crate) fn begin(&self, uses: T) {
        lock(&self.uses).push(uses);
    }

    /// Whether a job was submitted that nobody has waited for.
    pub(crate) fn any(&self) -> bool {
        !lock(&self.uses).is_empty()
    }

    /// `f` of what each job nobody has waited for uses.
    pub(crate) fn map<R>(&self, f: impl FnMut(&T) -> R) -> Vec<R> {
        lock(&self.uses).iter().map(f).collect()
    }

    /// Waits for the jobs with `wait`, which says whether they are over and gives an answer. What
    /// they use is let go of after that, and kept where they aren't. Where there's no job left, it
    /// isn't called: what the last ones used may be gone, and the driver may still look for it.
    pub(crate) fn wait<R>(&self, wait: impl FnOnce() -> (bool, R)) -> Option<R> {
        let claim = self.claim();
        // Those submitted by now, taken out only once they are over: a panic loses none.
        let submitted = lock(&self.uses).len();
        if submitted == 0 {
            return None;
        }
        let (done, answer) = wait();
        let over: Vec<T> = match done {
            true => lock(&self.uses).drain(..submitted).collect(),
            false => Vec::new(),
        };
        // Dropping what they use may wait for the surfaces they read, whose answer is theirs too:
        // it is in before anybody else asks. No surface reads one that reads it, so nobody waits
        // for this claim meanwhile.
        drop(over);
        drop(claim);
        Some(answer)
    }

    /// Everything unfinished jobs use, for a caller that gives up waiting.
    pub(crate) fn take(&self) -> Vec<T> {
        std::mem::take(&mut *lock(&self.uses))
    }
}

/// `mutex`'s lock, whether or not a holder panicked: none leaves anything half done.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
