//! Which thread codes which row when: a wave of macroblock rows down each picture and across
//! pictures, after Meenderinck et al., "Parallel scalability of video decoders" (Journal of
//! Signal Processing Systems, 2009), whose dependencies an encoder has too.
//!
//! A row may be coded once the row above is ahead of it and the reference picture's rows it can
//! reach are deblocked. Nothing a row reads depends on when it is coded, so every number of
//! threads writes the same stream.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::chain::lock;
use crate::params::Shape;
use crate::picture::{Event, Picture};
use crate::plane::Window;
use crate::row::{self, AHEAD, BELOW};

/// A picture some of whose rows no thread has taken yet.
#[derive(Debug)]
struct Active {
    picture: Arc<Picture>,
    reference: Option<Arc<Picture>>,
    /// The next row to take.
    next: usize,
}

impl Active {
    /// Whether the next row can be coded now.
    fn ready(&self) -> bool {
        let (rows, columns) = (self.picture.rows, self.picture.columns);
        let above = self.next.checked_sub(1);
        let above = above.and_then(|above| self.picture.lines.get(above));
        let reaches = |r: &Arc<Picture>| r.ready() >= (self.next + BELOW + 1).min(rows);
        above.is_none_or(|a| a.done() >= AHEAD.min(columns))
            && self.reference.as_ref().is_none_or(reaches)
    }
}

#[derive(Debug, Default)]
struct State {
    /// In coding order.
    active: VecDeque<Active>,
    /// No more pictures come.
    closed: bool,
}

/// A row to code.
#[derive(Debug)]
struct Task {
    picture: Arc<Picture>,
    reference: Option<Arc<Picture>>,
    row: usize,
}

/// The pictures in work, shared by the threads that code them.
#[derive(Debug)]
pub(crate) struct Flow {
    shape: Shape,
    state: Mutex<State>,
    changed: Condvar,
    /// A thread stopped in the middle of its work, so the job can't end.
    failed: AtomicBool,
}

/// Sets [`Flow::failed`] if its thread stops before it is told that all is well.
struct Watch<'a>(&'a Flow);

impl Drop for Watch<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.failed.store(true, Ordering::Relaxed);
            self.0.wake_all();
        }
    }
}

impl Flow {
    pub(crate) fn new(shape: Shape) -> Self {
        Self {
            shape,
            state: Mutex::default(),
            changed: Condvar::new(),
            failed: AtomicBool::new(false),
        }
    }

    /// Whether a thread stopped in the middle of its work.
    pub(crate) fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Adds a picture to code.
    pub(crate) fn push(&self, picture: Arc<Picture>, reference: Option<Arc<Picture>>) {
        lock(&self.state).active.push_back(Active {
            picture,
            reference,
            next: 0,
        });
        self.changed.notify_one();
    }

    /// Says that no more pictures come, or that the job is given up.
    pub(crate) fn close(&self, abandon: bool) {
        let mut state = lock(&self.state);
        state.closed = true;
        if abandon {
            state.active.clear();
        }
        drop(state);
        self.changed.notify_all();
    }

    /// Codes rows until no more pictures come and every row is taken.
    pub(crate) fn work(&self) {
        self.help(|state| state.closed && state.active.is_empty());
    }

    /// Codes rows until `enough` says so, or the job fails.
    pub(crate) fn work_until(&self, enough: impl Fn() -> bool) {
        self.help(|_| enough());
    }

    fn help(&self, enough: impl Fn(&State) -> bool) {
        let _watch = Watch(self);
        let mut window = Window::default();
        let mut state = lock(&self.state);
        while !self.failed() && !enough(&state) {
            let Some(task) = take(&mut state) else {
                state = self.wait(state);
                continue;
            };
            let more = state.active.iter().any(Active::ready);
            drop(state);
            if more {
                self.changed.notify_one();
            }
            self.code(&task, &mut window);
            drop(task);
            state = lock(&self.state);
        }
        // This thread may have been woken for a row it isn't going to take.
        if state.active.iter().any(Active::ready) {
            self.changed.notify_one();
        }
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        let state = self.changed.wait(state);
        state.unwrap_or_else(PoisonError::into_inner)
    }

    fn code(&self, task: &Task, window: &mut Window) {
        let reference = task.reference.as_deref();
        let tell = |event| match event {
            Event::Strip => self.wake_one(),
            Event::Done => self.wake_all(),
        };
        let ahead = || self.wake_one();
        let row = row::code(
            &task.picture,
            reference,
            task.row,
            window,
            &self.failed,
            ahead,
        );
        if let Some(row) = row {
            task.picture.finish(&self.shape, task.row, row, tell);
        }
    }

    /// Wakes a thread, whoever waits having either seen what changed or begun to wait.
    fn wake_one(&self) {
        drop(lock(&self.state));
        self.changed.notify_one();
    }

    fn wake_all(&self) {
        drop(lock(&self.state));
        self.changed.notify_all();
    }
}

/// The first row that can be coded, of the first picture that has one.
fn take(state: &mut State) -> Option<Task> {
    let at = state.active.iter().position(Active::ready)?;
    let active = state.active.get_mut(at)?;
    let task = Task {
        picture: Arc::clone(&active.picture),
        reference: active.reference.clone(),
        row: active.next,
    };
    active.next += 1;
    if active.next == active.picture.rows {
        state.active.remove(at);
    }
    Some(task)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_stops_ends_every_wait() {
        let shape = Shape::new(64, 48, [25, 1]).unwrap();
        let flow = Flow::new(shape);
        std::thread::scope(|s| {
            let waiting = s.spawn(|| flow.work());
            let stopped = s.spawn(|| {
                let _watch = Watch(&flow);
                panic!("a stopped thread, as the test asks");
            });
            assert!(stopped.join().is_err());
            waiting.join().unwrap();
        });
        assert!(flow.failed());
        // Nothing that waits for the lost work waits for ever.
        flow.work_until(|| false);
    }
}
