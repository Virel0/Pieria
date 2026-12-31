//! Which threads work when frames are coded beside each other: a frame others wait for
//! has every thread it was given, and a frame nothing waits for codes on whatever threads
//! the other leaves idle, a job at a time.

use std::sync::{Condvar, Mutex};

/// How many threads are at work, on every frame in hand.
#[derive(Debug, Default)]
pub(crate) struct Turns {
    busy: Mutex<usize>,
    more: Condvar,
}

/// Which threads a frame's jobs run on.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Share<'a> {
    pub(crate) turns: &'a Turns,
    /// For a frame that yields to others: how many threads may be at work for one of its
    /// own to take a job.
    pub(crate) under: Option<usize>,
}

/// One thread's place among those at work, given up when dropped.
pub(super) struct Turn<'a> {
    share: Share<'a>,
    held: bool,
}

impl<'a> Turn<'a> {
    /// A place for a thread of a frame with `share`, taken by [`Turn::renew`].
    pub(super) fn new(share: Share<'a>) -> Self {
        Self { share, held: false }
    }

    /// Takes a place for one more job: at once for a frame others wait for, and as soon as
    /// few enough threads are at work for one that yields. The thread must hold nothing
    /// that another waits for.
    pub(super) fn renew(&mut self) {
        match self.share.under {
            None if self.held => {}
            None => self.take(),
            Some(under) => {
                self.give();
                let Ok(mut busy) = self.share.turns.busy.lock() else {
                    return;
                };
                while *busy >= under.max(1) {
                    match self.share.turns.more.wait(busy) {
                        Ok(b) => busy = b,
                        Err(_) => return,
                    }
                }
                *busy += 1;
                self.held = true;
            }
        }
    }

    /// Takes a place without waiting for one.
    pub(super) fn take(&mut self) {
        if !self.held
            && let Ok(mut busy) = self.share.turns.busy.lock()
        {
            *busy += 1;
            self.held = true;
        }
    }

    /// Gives the place up, while the thread waits or once it is done.
    pub(super) fn give(&mut self) {
        if std::mem::take(&mut self.held)
            && let Ok(mut busy) = self.share.turns.busy.lock()
        {
            *busy -= 1;
            drop(busy);
            self.share.turns.more.notify_one();
        }
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.give();
    }
}
